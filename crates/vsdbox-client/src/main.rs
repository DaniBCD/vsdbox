mod library;

use bevy::app::AppExit;
use bevy::asset::RenderAssetUsages;
use bevy::camera::ScalingMode;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::input::ButtonState;
use bevy::light::GlobalAmbientLight;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::picking::events::{PointerClick, PointerEnter, PointerLeave};
use bevy::picking::Pickable;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use clap::Parser;
use library::{EntryKind, GameLibrary, LibraryEntry};
use std::collections::{HashMap, HashSet};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use vsdbox_abi::InputFrame;
use vsdbox_dsl::ir::{CompiledGame, HudWidgetConfig, HudWidgetKind, PlayerMode};
use vsdbox_geom::{GeomMesh, Material, SurfacePattern};
use vsdbox_render::hud as shared_hud;
use vsdbox_sim::LiveSession;

#[derive(Parser)]
#[command(
    name = "vsdbox-client",
    version,
    about = "vsdbox Desktop Launcher & 3D Player"
)]
struct ClientArgs {
    /// Optional path to a .vsd or .vsdpkg file to launch directly (omit to open the Launcher)
    file: Option<PathBuf>,
    /// Watch the .vsd file and hot-reload on save
    #[arg(long)]
    watch: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppScreen {
    Library,
    Playing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModalKind {
    None,
    AddGame,
    CreateWorld,
}

#[derive(Resource)]
struct LauncherState {
    screen: AppScreen,
    paused: bool,
    modal: ModalKind,
    dev_mode: bool,
    input_buffer: String,
    library: GameLibrary,
    selected_idx: Option<usize>,
    toast: Option<String>,
    ui_dirty: bool,
    active_file: Option<PathBuf>,
    watch: bool,
    watched_files: Vec<(PathBuf, Option<SystemTime>)>,
    watch_timer: Timer,
}

#[derive(Resource)]
struct SimState {
    session: Option<LiveSession>,
    game_title: String,
    status_error: Option<String>,
    camera_idx: usize,
    yaw: f32,
    pitch: f32,
    is_fps: bool,
}

#[derive(Resource, Default)]
struct AssetRegistry {
    part_meshes: HashMap<String, Vec<(Handle<Mesh>, Handle<StandardMaterial>)>>,
    player_mesh: Option<Vec<(Handle<Mesh>, Handle<StandardMaterial>)>>,
    spawned: HashMap<u32, Entity>,
    spawned_lights: Vec<Entity>,
}

#[derive(Resource, Default)]
struct PendingUiActions(Vec<UiAction>);

#[derive(Resource, Default)]
struct ThumbnailCache {
    handles: HashMap<PathBuf, Option<Handle<Image>>>,
}

#[derive(Component)]
struct UiRoot;

#[derive(Component)]
struct HudTickText;

#[derive(Clone)]
enum HudUpdateKind {
    Text,
    BarReadout { max: f32 },
    Table,
    Banner(HudWidgetConfig),
}

#[derive(Component)]
struct HudWidgetValueText {
    field: String,
    kind: HudUpdateKind,
}

#[derive(Component)]
struct HudBarFill {
    field: String,
    max: f32,
}

#[derive(Component)]
struct HudBannerContainer {
    widget: HudWidgetConfig,
}

#[derive(Component)]
struct SimVisualEntity;

#[derive(Component)]
struct MainCamera;

#[derive(Component)]
struct SunLight;

#[derive(Component, Clone, Copy)]
struct HoverStyle {
    normal: Color,
    hover: Color,
}

#[derive(Clone)]
enum UiAction {
    SelectEntry(usize),
    PlayEntry(usize),
    PlaySelected,
    VerifySelected,
    PackSelected,
    RemoveSelected,
    ToggleDevMode,
    OpenAddModal,
    OpenCreateModal,
    ScanExamples,
    AddCandidate(PathBuf),
    ConfirmModal,
    CancelModal,
    DismissToast,
    OpenPauseMenu,
    ResumeGame,
    RestartGame,
    SwitchCamera,
    BackToLibrary,
    QuitApp,
}

// Modern dark slate theme palette
const BG_CANVAS: Color = Color::srgb(0.043, 0.059, 0.098); // #0B0F19
const BG_SIDEBAR: Color = Color::srgb(0.063, 0.086, 0.141); // #101624
const BG_SURFACE: Color = Color::srgb(0.086, 0.118, 0.188); // #161E30
const BG_CARD: Color = Color::srgb(0.106, 0.145, 0.227); // #1B253A
const BG_CARD_HOVER: Color = Color::srgb(0.137, 0.188, 0.290); // #23304A
const BG_CARD_SEL: Color = Color::srgb(0.133, 0.204, 0.325); // #223453
const BORDER_SUBTLE: Color = Color::srgba(0.55, 0.65, 0.85, 0.12);
const BORDER_ACCENT: Color = Color::srgb(0.22, 0.74, 0.97); // #38BDF8

const BTN_PLAY: Color = Color::srgb(0.063, 0.725, 0.506); // #10B981
const BTN_PLAY_HOVER: Color = Color::srgb(0.133, 0.827, 0.588);
const BTN_PRIMARY: Color = Color::srgb(0.145, 0.545, 0.922);
const BTN_PRIMARY_HOVER: Color = Color::srgb(0.245, 0.645, 0.980);
const BTN_GHOST: Color = Color::srgb(0.133, 0.176, 0.267);
const BTN_GHOST_HOVER: Color = Color::srgb(0.188, 0.243, 0.357);
const BTN_NAV_ACTIVE: Color = Color::srgb(0.125, 0.215, 0.345);
const BTN_DANGER: Color = Color::srgb(0.66, 0.20, 0.25);
const BTN_DANGER_HOVER: Color = Color::srgb(0.80, 0.26, 0.31);
const BTN_AMBER: Color = Color::srgb(0.76, 0.50, 0.12);
const BTN_AMBER_HOVER: Color = Color::srgb(0.86, 0.60, 0.18);

const TEXT_PRIMARY: Color = Color::srgb(0.95, 0.97, 1.0);
const TEXT_SECONDARY: Color = Color::srgb(0.64, 0.72, 0.84);
const TEXT_DIM: Color = Color::srgb(0.46, 0.54, 0.67);
const ACCENT_CYAN: Color = Color::srgb(0.22, 0.78, 0.98);
const ACCENT_GREEN: Color = Color::srgb(0.20, 0.85, 0.58);

fn main() {
    let args = ClientArgs::parse();
    let mut library = GameLibrary::load_or_init();

    let (initial_screen, active_file, selected_idx, watched_files) =
        if let Some(file) = args.file {
            let watched = snapshot_watched_files(vec![file.clone()]);
            let sel = match library.add_path(&file) {
                Ok((_, idx)) => Some(idx),
                Err(_) => (!library.entries.is_empty()).then_some(0),
            };
            (AppScreen::Playing, Some(file), sel, watched)
        } else {
            let sel = (!library.entries.is_empty()).then_some(0);
            (AppScreen::Library, None, sel, Vec::new())
        };

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "vsdbox".to_string(),
                resolution: (1280u32, 760u32).into(),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.85, 0.90, 1.0),
            brightness: 260.0,
            ..default()
        })
        .insert_resource(LauncherState {
            screen: initial_screen,
            paused: false,
            modal: ModalKind::None,
            dev_mode: false,
            input_buffer: String::new(),
            library,
            selected_idx,
            toast: None,
            ui_dirty: true,
            active_file,
            watch: args.watch,
            watched_files,
            watch_timer: Timer::new(Duration::from_millis(250), TimerMode::Repeating),
        })
        .insert_resource(SimState {
            session: None,
            game_title: String::new(),
            status_error: None,
            camera_idx: 0,
            yaw: 0.0,
            pitch: -0.08,
            is_fps: false,
        })
        .init_resource::<AssetRegistry>()
        .init_resource::<PendingUiActions>()
        .init_resource::<ThumbnailCache>()
        .add_observer(on_pointer_enter)
        .add_observer(on_pointer_leave)
        .add_systems(Startup, setup_scene)
        .add_systems(
            Update,
            (
                handle_text_input,
                handle_ui_buttons,
                handle_shortcuts,
                generate_next_thumbnail,
                rebuild_ui_when_dirty,
                poll_hot_reload,
                update_fps_look,
                update_camera,
                update_hud,
            ),
        )
        .add_systems(FixedUpdate, step_simulation_and_sync)
        .run();
}

fn on_pointer_enter(
    ev: On<PointerEnter>,
    mut query: Query<(&HoverStyle, &mut BackgroundColor)>,
) {
    if let Ok((style, mut bg)) = query.get_mut(ev.entity) {
        bg.0 = style.hover;
    }
}

fn on_pointer_leave(
    ev: On<PointerLeave>,
    mut query: Query<(&HoverStyle, &mut BackgroundColor)>,
) {
    if let Ok((style, mut bg)) = query.get_mut(ev.entity) {
        bg.0 = style.normal;
    }
}

#[allow(clippy::too_many_arguments)]
fn setup_scene(
    mut commands: Commands,
    mut launcher: ResMut<LauncherState>,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut clear_color: ResMut<ClearColor>,
    mut ambient: ResMut<GlobalAmbientLight>,
    mut fixed_time: ResMut<Time<Fixed>>,
) {
    clear_color.0 = BG_CANVAS;

    // Use AcesFitted tonemapping so no LUT assets (`tonemapping_luts`) are needed,
    // avoiding the magenta fallback texture on Windows/Linux/macOS.
    let cam_ent = commands
        .spawn((
            Camera3d::default(),
            Tonemapping::AcesFitted,
            DistanceFog {
                color: Color::srgba(0.45, 0.68, 0.90, 1.0),
                falloff: FogFalloff::from_visibility(180.0),
                ..default()
            },
            Transform::from_xyz(16.0, 12.0, 16.0).looking_at(Vec3::ZERO, Vec3::Y),
            MainCamera,
        ))
        .id();

    let sun_ent = commands
        .spawn((
            DirectionalLight {
                illuminance: 12_000.0,
                shadow_maps_enabled: true,
                ..default()
            },
            Transform::from_xyz(12.0, 24.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
            SunLight,
        ))
        .id();

    if launcher.screen == AppScreen::Playing {
        if let Some(file) = launcher.active_file.clone() {
            let mut fog_out = DistanceFog::default();
            let mut sun_out = DirectionalLight {
                illuminance: 12_000.0,
                shadow_maps_enabled: true,
                ..default()
            };
            if let Some(deps) = load_game_into_scene(
                &file,
                &mut commands,
                &mut sim,
                &mut registry,
                &mut meshes,
                &mut materials,
                &mut images,
                &mut clear_color,
                &mut ambient,
                &mut fog_out,
                &mut sun_out,
                &mut fixed_time,
            ) {
                launcher.watched_files = snapshot_watched_files(deps);
            }
            commands.entity(cam_ent).insert(fog_out);
            commands.entity(sun_ent).insert(sun_out);
        }
    }
    launcher.ui_dirty = true;
}

fn apply_sky_atmosphere(
    sky: &str,
    clear_color: &mut ClearColor,
    ambient: &mut GlobalAmbientLight,
    fog: &mut DistanceFog,
    sun: &mut DirectionalLight,
) {
    match sky {
        "flat" => {
            clear_color.0 = Color::srgb(0.062, 0.092, 0.165);
            ambient.color = Color::srgb(0.95, 0.97, 1.0);
            ambient.brightness = 520.0;
            sun.color = Color::srgb(0.98, 0.99, 1.0);
            sun.illuminance = 8_500.0;
            fog.color = Color::srgba(0.062, 0.092, 0.165, 0.0);
            fog.falloff = FogFalloff::from_visibility(10_000.0);
        }
        "sunset" => {
            clear_color.0 = Color::srgb(0.84, 0.50, 0.34);
            ambient.color = Color::srgb(1.0, 0.78, 0.62);
            ambient.brightness = 320.0;
            sun.color = Color::srgb(1.0, 0.86, 0.68);
            sun.illuminance = 13_500.0;
            fog.color = Color::srgba(0.84, 0.52, 0.36, 1.0);
            fog.falloff = FogFalloff::from_visibility(160.0);
        }
        "night" => {
            clear_color.0 = Color::srgb(0.025, 0.038, 0.088);
            ambient.color = Color::srgb(0.42, 0.56, 0.92);
            ambient.brightness = 180.0;
            sun.color = Color::srgb(0.55, 0.72, 1.0);
            sun.illuminance = 3_200.0;
            fog.color = Color::srgba(0.03, 0.045, 0.11, 1.0);
            fog.falloff = FogFalloff::from_visibility(140.0);
        }
        "studio" => {
            clear_color.0 = Color::srgb(0.24, 0.27, 0.33);
            ambient.color = Color::srgb(0.92, 0.95, 1.0);
            ambient.brightness = 420.0;
            sun.color = Color::srgb(1.0, 0.98, 0.96);
            sun.illuminance = 10_000.0;
            fog.color = Color::srgba(0.24, 0.27, 0.33, 1.0);
            fog.falloff = FogFalloff::from_visibility(220.0);
        }
        _ => {
            clear_color.0 = Color::srgb(0.46, 0.73, 0.95);
            ambient.color = Color::srgb(0.84, 0.92, 1.0);
            ambient.brightness = 360.0;
            sun.color = Color::srgb(1.0, 0.97, 0.91);
            sun.illuminance = 15_000.0;
            fog.color = Color::srgba(0.55, 0.78, 0.95, 1.0);
            fog.falloff = FogFalloff::from_visibility(200.0);
        }
    }
}

fn clear_active_scene(
    commands: &mut Commands,
    sim: &mut SimState,
    registry: &mut AssetRegistry,
    clear_color: &mut ClearColor,
) {
    for (_, ent) in registry.spawned.drain() {
        commands.entity(ent).despawn();
    }
    for l_ent in registry.spawned_lights.drain(..) {
        commands.entity(l_ent).despawn();
    }
    registry.part_meshes.clear();
    registry.player_mesh = None;
    sim.session = None;
    sim.is_fps = false;
    sim.status_error = None;
    clear_color.0 = BG_CANVAS;
}

fn snapshot_watched_files(paths: Vec<PathBuf>) -> Vec<(PathBuf, Option<SystemTime>)> {
    paths
        .into_iter()
        .map(|p| {
            let mtime = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
            (p, mtime)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn load_game_into_scene(
    path: &PathBuf,
    commands: &mut Commands,
    sim: &mut SimState,
    registry: &mut AssetRegistry,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    clear_color: &mut ClearColor,
    ambient: &mut GlobalAmbientLight,
    fog: &mut DistanceFog,
    sun: &mut DirectionalLight,
    fixed_time: &mut Time<Fixed>,
) -> Option<Vec<PathBuf>> {
    clear_active_scene(commands, sim, registry, clear_color);
    sim.camera_idx = 0;
    sim.yaw = 0.0;
    sim.pitch = -0.06;

    let is_pkg = EntryKind::from_path(path) == Some(EntryKind::Vsdpkg);

    let (game, deps) = if is_pkg {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                sim.status_error = Some(format!("Could not read game file: {}", e));
                return None;
            }
        };
        match vsdbox_dsl::pkg::unpack_vsdpkg(&bytes) {
            Ok((_manifest, g, _glb)) => (g, vec![path.clone()]),
            Err(e) => {
                sim.status_error = Some(format!("Could not open package: {}", e));
                return None;
            }
        }
    } else {
        match vsdbox_dsl::compile_file_with_deps(path) {
            Ok((g, deps)) => (g, deps),
            Err(diags) => {
                let first = diags
                    .first()
                    .map(|d| {
                        if let Some(f) = &d.file {
                            format!("{}: {}", f, d.message)
                        } else {
                            d.message.clone()
                        }
                    })
                    .unwrap_or_else(|| "Could not compile game".to_string());
                sim.status_error = Some(first);
                return None;
            }
        }
    };

    let session = match LiveSession::new(&game, game.world.seed) {
        Ok(s) => s,
        Err(e) => {
            sim.status_error = Some(format!("Failed to start game: {}", e.details));
            return Some(deps);
        }
    };

    fixed_time.set_timestep_hz(game.world.tick_hz.max(1) as f64);
    apply_sky_atmosphere(&game.world.sky, clear_color, ambient, fog, sun);

    for (name, gm) in &game.parts {
        let subs = build_part_submeshes(gm, meshes, materials, images);
        registry.part_meshes.insert(name.clone(), subs);
    }

    for l in &game.lights {
        let ent = commands
            .spawn((
                PointLight {
                    color: Color::srgb(l.color[0], l.color[1], l.color[2]),
                    intensity: l.intensity * 9_000.0,
                    range: l.radius,
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::from_xyz(l.at.x, l.at.y, l.at.z),
            ))
            .id();
        registry.spawned_lights.push(ent);
    }

    if let Some(pl) = &game.player {
        sim.is_fps = matches!(pl.mode, PlayerMode::Fps);
        let mut pm = GeomMesh::make_cylinder(pl.radius, pl.height, 16);
        pm.apply_material(Material {
            color: [0.18, 0.82, 0.78],
            roughness: 0.45,
            ..Default::default()
        });
        registry.player_mesh = Some(build_part_submeshes(&pm, meshes, materials, images));
    }

    sim.game_title = game.world.title.clone();
    sim.status_error = None;
    sim.session = Some(session);
    Some(deps)
}

// ============================================================================
// VISUAL HELPERS FOR MODERN END-USER LAUNCHER
// ============================================================================

fn sky_palette(sky: &str, title: &str) -> (Color, Color, &'static str) {
    let hash = title
        .bytes()
        .fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
    match sky {
        "flat" => (
            Color::srgb(0.11, 0.14, 0.28),
            Color::srgb(0.66, 0.54, 0.98),
            "2D Arcade",
        ),
        "night" => (
            Color::srgb(0.08, 0.13, 0.28),
            Color::srgb(0.18, 0.84, 0.98),
            "Night World",
        ),
        "sunset" => (
            Color::srgb(0.32, 0.15, 0.16),
            Color::srgb(0.98, 0.58, 0.24),
            "Sunset World",
        ),
        "studio" => (
            Color::srgb(0.16, 0.20, 0.28),
            Color::srgb(0.62, 0.74, 0.96),
            "Arena",
        ),
        _ => {
            if hash % 2 == 0 {
                (
                    Color::srgb(0.09, 0.22, 0.34),
                    Color::srgb(0.24, 0.82, 0.68),
                    "Daylight World",
                )
            } else {
                (
                    Color::srgb(0.12, 0.20, 0.36),
                    Color::srgb(0.34, 0.72, 0.98),
                    "Daylight World",
                )
            }
        }
    }
}

fn title_monogram(title: &str) -> String {
    let words: Vec<&str> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    match words.len() {
        0 => "VS".to_string(),
        1 => words[0]
            .chars()
            .take(2)
            .collect::<String>()
            .to_uppercase(),
        _ => {
            let a = words[0].chars().next().unwrap_or('V');
            let b = words[1].chars().next().unwrap_or('S');
            format!("{}{}", a, b).to_uppercase()
        }
    }
}

fn friendly_candidate_name(path: &PathBuf) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Game");
    let stripped = stem
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '_' || c == '-');
    let base = if stripped.is_empty() { stem } else { stripped };
    base.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chs = w.chars();
            match chs.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chs.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn humanize_hud_key(key: &str) -> String {
    key.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chs = w.chars();
            match chs.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chs.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn entry_friendly_status(entry: &LibraryEntry) -> (&'static str, Color) {
    if entry.last_error.is_some() || entry.verdict.as_deref() == Some("FAIL") {
        ("Needs attention", Color::srgb(0.96, 0.45, 0.45))
    } else if entry.verdict.as_deref() == Some("PASS") {
        ("Verified", ACCENT_GREEN)
    } else {
        ("Ready to play", TEXT_SECONDARY)
    }
}

// ============================================================================
// REAL 3D COVER THUMBNAIL GENERATION & DISK CACHE (~/.vsdbox/thumbs/)
// ============================================================================

const THUMB_W: u32 = 320;
const THUMB_H: u32 = 180;

fn generate_next_thumbnail(
    mut launcher: ResMut<LauncherState>,
    mut thumbs: ResMut<ThumbnailCache>,
    mut images: ResMut<Assets<Image>>,
) {
    if launcher.screen != AppScreen::Library {
        return;
    }

    // Prioritize the currently selected entry so the hero banner appears first
    let mut target_path: Option<PathBuf> = None;
    if let Some(sel) = launcher.selected_idx {
        if let Some(entry) = launcher.library.entries.get(sel) {
            if !thumbs.handles.contains_key(&entry.path) {
                target_path = Some(entry.path.clone());
            }
        }
    }
    if target_path.is_none() {
        for entry in &launcher.library.entries {
            if !thumbs.handles.contains_key(&entry.path) {
                target_path = Some(entry.path.clone());
                break;
            }
        }
    }

    let Some(path) = target_path else {
        return;
    };

    let handle = load_or_render_thumbnail(&path).map(|(w, h, rgba)| {
        let mut img = Image::new(
            Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
        images.add(img)
    });

    thumbs.handles.insert(path, handle);
    launcher.ui_dirty = true;
}

fn thumbnail_cache_path(game_path: &Path) -> PathBuf {
    let mtime_secs = std::fs::metadata(game_path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let key = format!("{}@{}", game_path.to_string_lossy(), mtime_secs);
    let mut h: u64 = 0xcbf29ce484222325;
    for b in key.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    GameLibrary::default_root_dir()
        .join("thumbs")
        .join(format!("{:016x}.png", h))
}

fn load_cached_png(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let file = std::fs::File::open(path).ok()?;
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buf.truncate(info.buffer_size());
    Some((info.width, info.height, buf))
}

fn save_cached_png(path: &Path, w: u32, h: u32, rgba: &[u8]) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(file) = std::fs::File::create(path) {
        let mut encoder = png::Encoder::new(BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        if let Ok(mut writer) = encoder.write_header() {
            let _ = writer.write_image_data(rgba);
        }
    }
}

fn load_or_render_thumbnail(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let cache_path = thumbnail_cache_path(path);
    if let Some(cached) = load_cached_png(&cache_path) {
        return Some(cached);
    }

    let is_pkg = EntryKind::from_path(path) == Some(EntryKind::Vsdpkg);
    let game = if is_pkg {
        let bytes = std::fs::read(path).ok()?;
        let (_manifest, g, _glb) = vsdbox_dsl::pkg::unpack_vsdpkg(&bytes).ok()?;
        g
    } else {
        vsdbox_dsl::compile_file(path).ok()?
    };

    let snap = vsdbox_sim::simulate_to_tick(&game, 0, None).ok()?;
    let cam = vsdbox_render::resolve_camera(&game, None);
    let rgba = vsdbox_render::render_snapshot_rgba(
        &game,
        &snap,
        &cam,
        vsdbox_render::RenderOptions {
            width: THUMB_W,
            height: THUMB_H,
            show_hud: false,
        },
    );
    save_cached_png(&cache_path, THUMB_W, THUMB_H, &rgba);
    Some((THUMB_W, THUMB_H, rgba))
}

// ============================================================================
// UI REBUILD & INTERACTION SYSTEMS
// ============================================================================

fn rebuild_ui_when_dirty(
    mut commands: Commands,
    mut launcher: ResMut<LauncherState>,
    sim: Res<SimState>,
    thumbs: Res<ThumbnailCache>,
    existing_roots: Query<Entity, With<UiRoot>>,
) {
    if !launcher.ui_dirty {
        return;
    }
    launcher.ui_dirty = false;

    for ent in &existing_roots {
        commands.entity(ent).despawn();
    }

    match launcher.screen {
        AppScreen::Library => spawn_library_ui(&mut commands, &launcher, &thumbs),
        AppScreen::Playing => spawn_playing_ui(&mut commands, &launcher, &sim),
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_pill_button(
    parent: &mut ChildSpawnerCommands,
    label: &str,
    bg: Color,
    hover_bg: Color,
    text_color: Color,
    action: UiAction,
    font_size: f32,
    pad_x: f32,
    pad_y: f32,
    radius: f32,
) {
    parent
        .spawn((
            Node {
                padding: UiRect::axes(Val::Px(pad_x), Val::Px(pad_y)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(Val::Px(radius)),
                ..default()
            },
            BackgroundColor(bg),
            HoverStyle {
                normal: bg,
                hover: hover_bg,
            },
        ))
        .observe(
            move |mut ev: On<PointerClick>, mut pending: ResMut<PendingUiActions>| {
                ev.propagate(false);
                pending.0.push(action.clone());
            },
        )
        .with_children(|b| {
            b.spawn((
                Text::new(label),
                TextFont {
                    font_size: FontSize::Px(font_size),
                    ..default()
                },
                TextColor(text_color),
                Pickable::IGNORE,
            ));
        });
}

fn spawn_nav_item(
    parent: &mut ChildSpawnerCommands,
    label: &str,
    active: bool,
    action: UiAction,
) {
    let normal = if active { BTN_NAV_ACTIVE } else { Color::NONE };
    let hover = if active {
        BTN_NAV_ACTIVE
    } else {
        BG_CARD
    };
    let txt_col = if active { TEXT_PRIMARY } else { TEXT_SECONDARY };
    let border = if active {
        BorderColor::all(Color::srgba(0.22, 0.74, 0.97, 0.35))
    } else {
        BorderColor::all(Color::NONE)
    };

    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(14.0), Val::Px(11.0)),
                justify_content: JustifyContent::FlexStart,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(10.0)),
                ..default()
            },
            BackgroundColor(normal),
            border,
            HoverStyle { normal, hover },
        ))
        .observe(
            move |_: On<PointerClick>, mut pending: ResMut<PendingUiActions>| {
                pending.0.push(action.clone());
            },
        )
        .with_children(|row| {
            row.spawn((
                Text::new(label),
                TextFont {
                    font_size: FontSize::Px(15.0),
                    ..default()
                },
                TextColor(txt_col),
                Pickable::IGNORE,
            ));
        });
}

fn spawn_library_ui(commands: &mut Commands, launcher: &LauncherState, thumbs: &ThumbnailCache) {
    let selected_entry = launcher
        .selected_idx
        .and_then(|i| launcher.library.entries.get(i));

    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                ..default()
            },
            BackgroundColor(BG_CANVAS),
            UiRoot,
        ))
        .with_children(|root| {
            // ================================================================
            // 1. LEFT SIDEBAR
            // ================================================================
            root.spawn((
                Node {
                    width: Val::Px(225.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    justify_content: JustifyContent::SpaceBetween,
                    padding: UiRect::all(Val::Px(18.0)),
                    border: UiRect::right(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(BG_SIDEBAR),
                BorderColor::all(BORDER_SUBTLE),
            ))
            .with_children(|side| {
                // Top brand + primary navigation
                side.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(22.0),
                    ..default()
                })
                .with_children(|top| {
                    // Brand
                    top.spawn(Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(3.0),
                        padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                        ..default()
                    })
                    .with_children(|brand| {
                        brand.spawn((
                            Text::new("vsdbox"),
                            TextFont {
                                font_size: FontSize::Px(26.0),
                                ..default()
                            },
                            TextColor(TEXT_PRIMARY),
                            Pickable::IGNORE,
                        ));
                        brand.spawn((
                            Text::new("3D Games & Worlds"),
                            TextFont {
                                font_size: FontSize::Px(12.0),
                                ..default()
                            },
                            TextColor(ACCENT_CYAN),
                            Pickable::IGNORE,
                        ));
                    });

                    // Navigation links
                    top.spawn(Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(6.0),
                        ..default()
                    })
                    .with_children(|nav| {
                        spawn_nav_item(
                            nav,
                            "My Library",
                            launcher.modal == ModalKind::None,
                            UiAction::CancelModal,
                        );
                        spawn_nav_item(
                            nav,
                            "+ Add Game",
                            launcher.modal == ModalKind::AddGame,
                            UiAction::OpenAddModal,
                        );
                        spawn_nav_item(
                            nav,
                            "+ Create World",
                            launcher.modal == ModalKind::CreateWorld,
                            UiAction::OpenCreateModal,
                        );
                    });
                });

                // Bottom utility items
                side.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    ..default()
                })
                .with_children(|bot| {
                    let dev_label = if launcher.dev_mode {
                        "Developer Mode: ON"
                    } else {
                        "Developer Mode: OFF"
                    };
                    let dev_bg = if launcher.dev_mode {
                        BTN_NAV_ACTIVE
                    } else {
                        BG_SURFACE
                    };
                    spawn_pill_button(
                        bot,
                        dev_label,
                        dev_bg,
                        BG_CARD_HOVER,
                        if launcher.dev_mode {
                            ACCENT_CYAN
                        } else {
                            TEXT_DIM
                        },
                        UiAction::ToggleDevMode,
                        12.0,
                        12.0,
                        9.0,
                        8.0,
                    );
                    spawn_pill_button(
                        bot,
                        "Quit",
                        BG_SURFACE,
                        BTN_DANGER,
                        TEXT_SECONDARY,
                        UiAction::QuitApp,
                        13.0,
                        12.0,
                        9.0,
                        8.0,
                    );
                });
            });

            // ================================================================
            // 2. MAIN CONTENT AREA
            // ================================================================
            root.spawn(Node {
                flex_grow: 1.0,
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(26.0)),
                row_gap: Val::Px(20.0),
                overflow: Overflow::clip_y(),
                ..default()
            })
            .with_children(|main_col| {
                // Optional unobtrusive notification toast
                if let Some(msg) = &launcher.toast {
                    main_col
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                padding: UiRect::axes(Val::Px(16.0), Val::Px(10.0)),
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(10.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgb(0.08, 0.16, 0.26)),
                            BorderColor::all(Color::srgba(0.22, 0.74, 0.97, 0.35)),
                        ))
                        .with_children(|bar| {
                            bar.spawn((
                                Text::new(msg.clone()),
                                TextFont {
                                    font_size: FontSize::Px(13.0),
                                    ..default()
                                },
                                TextColor(TEXT_PRIMARY),
                                Pickable::IGNORE,
                            ));
                            spawn_pill_button(
                                bar,
                                "Dismiss",
                                Color::srgba(1.0, 1.0, 1.0, 0.08),
                                Color::srgba(1.0, 1.0, 1.0, 0.16),
                                TEXT_SECONDARY,
                                UiAction::DismissToast,
                                12.0,
                                10.0,
                                5.0,
                                6.0,
                            );
                        });
                }

                // ------------------------------------------------------------
                // FEATURED HERO BANNER (Selected Game)
                // ------------------------------------------------------------
                if let Some(entry) = selected_entry {
                    let (cover_bg, accent_col, world_tag) = sky_palette(&entry.sky, &entry.title);
                    let (status_txt, status_col) = entry_friendly_status(entry);

                    main_col
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                flex_direction: FlexDirection::Row,
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                padding: UiRect::all(Val::Px(22.0)),
                                column_gap: Val::Px(22.0),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(16.0)),
                                ..default()
                            },
                            BackgroundColor(BG_SURFACE),
                            BorderColor::all(BORDER_SUBTLE),
                        ))
                        .with_children(|hero| {
                            // Left: Stylized Cover Emblem + Title + Actions
                            hero.spawn(Node {
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(20.0),
                                flex_grow: 1.0,
                                ..default()
                            })
                            .with_children(|left| {
                                // Real 3D Cover Thumbnail (or monogram fallback while generating)
                                let hero_thumb = thumbs
                                    .handles
                                    .get(&entry.path)
                                    .and_then(|h| h.as_ref())
                                    .cloned();
                                if let Some(img_handle) = hero_thumb {
                                    left.spawn((
                                        Node {
                                            width: Val::Px(214.0),
                                            height: Val::Px(120.0),
                                            border: UiRect::all(Val::Px(2.0)),
                                            border_radius: BorderRadius::all(Val::Px(14.0)),
                                            overflow: Overflow::clip(),
                                            ..default()
                                        },
                                        BackgroundColor(cover_bg),
                                        BorderColor::all(accent_col),
                                        Pickable::IGNORE,
                                    ))
                                    .with_children(|cov| {
                                        cov.spawn((
                                            Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Percent(100.0),
                                                border_radius: BorderRadius::all(Val::Px(12.0)),
                                                ..default()
                                            },
                                            ImageNode::new(img_handle),
                                            Pickable::IGNORE,
                                        ));
                                    });
                                } else {
                                    left.spawn((
                                        Node {
                                            width: Val::Px(120.0),
                                            height: Val::Px(120.0),
                                            justify_content: JustifyContent::Center,
                                            align_items: AlignItems::Center,
                                            border: UiRect::all(Val::Px(2.0)),
                                            border_radius: BorderRadius::all(Val::Px(14.0)),
                                            ..default()
                                        },
                                        BackgroundColor(cover_bg),
                                        BorderColor::all(accent_col),
                                        Pickable::IGNORE,
                                    ))
                                    .with_children(|em| {
                                        em.spawn((
                                            Text::new(title_monogram(&entry.title)),
                                            TextFont {
                                                font_size: FontSize::Px(34.0),
                                                ..default()
                                            },
                                            TextColor(accent_col),
                                            Pickable::IGNORE,
                                        ));
                                    });
                                }

                                // Title, friendly tags, and buttons
                                left.spawn(Node {
                                    flex_direction: FlexDirection::Column,
                                    row_gap: Val::Px(10.0),
                                    flex_grow: 1.0,
                                    ..default()
                                })
                                .with_children(|info| {
                                    info.spawn((
                                        Text::new(entry.title.clone()),
                                        TextFont {
                                            font_size: FontSize::Px(26.0),
                                            ..default()
                                        },
                                        TextColor(TEXT_PRIMARY),
                                        Pickable::IGNORE,
                                    ));

                                    // Friendly tags row
                                    info.spawn(Node {
                                        column_gap: Val::Px(10.0),
                                        align_items: AlignItems::Center,
                                        ..default()
                                    })
                                    .with_children(|tags| {
                                        tags.spawn((
                                            Node {
                                                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                                                border_radius: BorderRadius::all(Val::Px(99.0)),
                                                ..default()
                                            },
                                            BackgroundColor(cover_bg),
                                            Pickable::IGNORE,
                                        ))
                                        .with_children(|p| {
                                            p.spawn((
                                                Text::new(world_tag),
                                                TextFont {
                                                    font_size: FontSize::Px(12.0),
                                                    ..default()
                                                },
                                                TextColor(accent_col),
                                                Pickable::IGNORE,
                                            ));
                                        });

                                        tags.spawn((
                                            Text::new(status_txt),
                                            TextFont {
                                                font_size: FontSize::Px(13.0),
                                                ..default()
                                            },
                                            TextColor(status_col),
                                            Pickable::IGNORE,
                                        ));
                                    });

                                    // Action buttons row
                                    info.spawn(Node {
                                        column_gap: Val::Px(10.0),
                                        row_gap: Val::Px(8.0),
                                        flex_wrap: FlexWrap::Wrap,
                                        align_items: AlignItems::Center,
                                        ..default()
                                    })
                                    .with_children(|acts| {
                                        spawn_pill_button(
                                            acts,
                                            "Play Now",
                                            BTN_PLAY,
                                            BTN_PLAY_HOVER,
                                            Color::srgb(0.03, 0.08, 0.07),
                                            UiAction::PlaySelected,
                                            16.0,
                                            26.0,
                                            11.0,
                                            10.0,
                                        );

                                        if launcher.dev_mode {
                                            spawn_pill_button(
                                                acts,
                                                "Verify",
                                                BTN_AMBER,
                                                BTN_AMBER_HOVER,
                                                TEXT_PRIMARY,
                                                UiAction::VerifySelected,
                                                13.0,
                                                14.0,
                                                10.0,
                                                8.0,
                                            );
                                            if entry.kind == EntryKind::Vsd {
                                                spawn_pill_button(
                                                    acts,
                                                    "Export .vsdpkg",
                                                    BTN_PRIMARY,
                                                    BTN_PRIMARY_HOVER,
                                                    TEXT_PRIMARY,
                                                    UiAction::PackSelected,
                                                    13.0,
                                                    14.0,
                                                    10.0,
                                                    8.0,
                                                );
                                            }
                                        }

                                        spawn_pill_button(
                                            acts,
                                            "Remove",
                                            BTN_GHOST,
                                            BTN_DANGER_HOVER,
                                            TEXT_SECONDARY,
                                            UiAction::RemoveSelected,
                                            13.0,
                                            14.0,
                                            10.0,
                                            8.0,
                                        );
                                    });

                                    // Optional Developer Metadata strip (hidden for normal users)
                                    if launcher.dev_mode {
                                        info.spawn((
                                            Text::new(format!(
                                                "{}  •  {}  •  {} parts  •  {} entities  •  {} bytes WASM",
                                                entry.path.display(),
                                                entry.kind.label(),
                                                entry.parts_count,
                                                entry.entities_count,
                                                entry.wasm_bytes,
                                            )),
                                            TextFont {
                                                font_size: FontSize::Px(11.0),
                                                ..default()
                                            },
                                            TextColor(TEXT_DIM),
                                            Pickable::IGNORE,
                                        ));
                                        if let Some(sum) = &entry.last_verify_summary {
                                            info.spawn((
                                                Text::new(format!("Verification: {}", sum)),
                                                TextFont {
                                                    font_size: FontSize::Px(11.0),
                                                    ..default()
                                                },
                                                TextColor(TEXT_SECONDARY),
                                                Pickable::IGNORE,
                                            ));
                                        }
                                    }
                                });
                            });
                        });
                }

                // ------------------------------------------------------------
                // LIBRARY SECTION HEADER
                // ------------------------------------------------------------
                main_col
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|hdr| {
                        hdr.spawn((
                            Text::new(format!(
                                "Your Games ({})",
                                launcher.library.entries.len()
                            )),
                            TextFont {
                                font_size: FontSize::Px(18.0),
                                ..default()
                            },
                            TextColor(TEXT_PRIMARY),
                            Pickable::IGNORE,
                        ));
                        hdr.spawn((
                            Text::new("Click a game to select, or press Enter to play"),
                            TextFont {
                                font_size: FontSize::Px(12.0),
                                ..default()
                            },
                            TextColor(TEXT_DIM),
                            Pickable::IGNORE,
                        ));
                    });

                // ------------------------------------------------------------
                // GAME CARDS GRID
                // ------------------------------------------------------------
                if launcher.library.entries.is_empty() {
                    main_col
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                flex_direction: FlexDirection::Column,
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                padding: UiRect::all(Val::Px(42.0)),
                                row_gap: Val::Px(14.0),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(16.0)),
                                ..default()
                            },
                            BackgroundColor(BG_SURFACE),
                            BorderColor::all(BORDER_SUBTLE),
                        ))
                        .with_children(|empty| {
                            empty.spawn((
                                Text::new("Your library is empty"),
                                TextFont {
                                    font_size: FontSize::Px(20.0),
                                    ..default()
                                },
                                TextColor(TEXT_PRIMARY),
                                Pickable::IGNORE,
                            ));
                            empty.spawn((
                                Text::new("Add games from disk or create your own 3D world to start playing."),
                                TextFont {
                                    font_size: FontSize::Px(14.0),
                                    ..default()
                                },
                                TextColor(TEXT_SECONDARY),
                                Pickable::IGNORE,
                            ));
                            empty
                                .spawn(Node {
                                    column_gap: Val::Px(10.0),
                                    ..default()
                                })
                                .with_children(|row| {
                                    spawn_pill_button(
                                        row,
                                        "+ Add Game",
                                        BTN_PRIMARY,
                                        BTN_PRIMARY_HOVER,
                                        TEXT_PRIMARY,
                                        UiAction::OpenAddModal,
                                        14.0,
                                        18.0,
                                        10.0,
                                        10.0,
                                    );
                                    spawn_pill_button(
                                        row,
                                        "Load Example Games",
                                        BTN_GHOST,
                                        BTN_GHOST_HOVER,
                                        TEXT_PRIMARY,
                                        UiAction::ScanExamples,
                                        14.0,
                                        18.0,
                                        10.0,
                                        10.0,
                                    );
                                });
                        });
                } else {
                    main_col
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            flex_wrap: FlexWrap::Wrap,
                            column_gap: Val::Px(14.0),
                            row_gap: Val::Px(14.0),
                            ..default()
                        })
                        .with_children(|grid| {
                            for (idx, entry) in launcher.library.entries.iter().enumerate() {
                                let is_sel = launcher.selected_idx == Some(idx);
                                let card_bg = if is_sel { BG_CARD_SEL } else { BG_CARD };
                                let border_col = if is_sel {
                                    BORDER_ACCENT
                                } else {
                                    BORDER_SUBTLE
                                };
                                let (cover_bg, accent_col, world_tag) =
                                    sky_palette(&entry.sky, &entry.title);

                                grid.spawn((
                                    Node {
                                        width: Val::Px(220.0),
                                        flex_direction: FlexDirection::Column,
                                        padding: UiRect::all(Val::Px(12.0)),
                                        row_gap: Val::Px(10.0),
                                        border: UiRect::all(Val::Px(if is_sel { 2.0 } else { 1.0 })),
                                        border_radius: BorderRadius::all(Val::Px(14.0)),
                                        ..default()
                                    },
                                    BackgroundColor(card_bg),
                                    BorderColor::all(border_col),
                                    HoverStyle {
                                        normal: card_bg,
                                        hover: BG_CARD_HOVER,
                                    },
                                ))
                                .observe(
                                    move |_: On<PointerClick>,
                                          mut pending: ResMut<PendingUiActions>| {
                                        pending.0.push(UiAction::SelectEntry(idx));
                                    },
                                )
                                .with_children(|card| {
                                    // Cover Banner (Real 3D Thumbnail or Monogram Fallback)
                                    let card_thumb = thumbs
                                        .handles
                                        .get(&entry.path)
                                        .and_then(|h| h.as_ref())
                                        .cloned();
                                    if let Some(img_handle) = card_thumb {
                                        card.spawn((
                                            Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Px(110.0),
                                                border_radius: BorderRadius::all(Val::Px(10.0)),
                                                overflow: Overflow::clip(),
                                                ..default()
                                            },
                                            BackgroundColor(cover_bg),
                                            Pickable::IGNORE,
                                        ))
                                        .with_children(|cov| {
                                            cov.spawn((
                                                Node {
                                                    width: Val::Percent(100.0),
                                                    height: Val::Percent(100.0),
                                                    border_radius: BorderRadius::all(Val::Px(10.0)),
                                                    ..default()
                                                },
                                                ImageNode::new(img_handle),
                                                Pickable::IGNORE,
                                            ));
                                            cov.spawn((
                                                Node {
                                                    position_type: PositionType::Absolute,
                                                    right: Val::Px(6.0),
                                                    bottom: Val::Px(6.0),
                                                    padding: UiRect::axes(Val::Px(7.0), Val::Px(2.0)),
                                                    border_radius: BorderRadius::all(Val::Px(6.0)),
                                                    ..default()
                                                },
                                                BackgroundColor(Color::srgba(0.04, 0.06, 0.11, 0.80)),
                                                Pickable::IGNORE,
                                            ))
                                            .with_children(|badge| {
                                                badge.spawn((
                                                    Text::new(world_tag),
                                                    TextFont {
                                                        font_size: FontSize::Px(10.0),
                                                        ..default()
                                                    },
                                                    TextColor(TEXT_PRIMARY),
                                                    Pickable::IGNORE,
                                                ));
                                            });
                                        });
                                    } else {
                                        card.spawn((
                                            Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Px(110.0),
                                                justify_content: JustifyContent::SpaceBetween,
                                                align_items: AlignItems::FlexEnd,
                                                padding: UiRect::all(Val::Px(10.0)),
                                                border_radius: BorderRadius::all(Val::Px(10.0)),
                                                ..default()
                                            },
                                            BackgroundColor(cover_bg),
                                            Pickable::IGNORE,
                                        ))
                                        .with_children(|cov| {
                                            cov.spawn((
                                                Text::new(title_monogram(&entry.title)),
                                                TextFont {
                                                    font_size: FontSize::Px(26.0),
                                                    ..default()
                                                },
                                                TextColor(accent_col),
                                                Pickable::IGNORE,
                                            ));
                                            cov.spawn((
                                                Text::new(world_tag),
                                                TextFont {
                                                    font_size: FontSize::Px(11.0),
                                                    ..default()
                                                },
                                                TextColor(TEXT_SECONDARY),
                                                Pickable::IGNORE,
                                            ));
                                        });
                                    }

                                    // Title
                                    card.spawn((
                                        Text::new(entry.title.clone()),
                                        TextFont {
                                            font_size: FontSize::Px(15.0),
                                            ..default()
                                        },
                                        TextColor(TEXT_PRIMARY),
                                        Pickable::IGNORE,
                                    ));

                                    // Footer row with quick Play button
                                    card.spawn(Node {
                                        width: Val::Percent(100.0),
                                        justify_content: JustifyContent::SpaceBetween,
                                        align_items: AlignItems::Center,
                                        ..default()
                                    })
                                    .with_children(|ftr| {
                                        let (st_txt, st_col) = entry_friendly_status(entry);
                                        ftr.spawn((
                                            Text::new(st_txt),
                                            TextFont {
                                                font_size: FontSize::Px(11.0),
                                                ..default()
                                            },
                                            TextColor(st_col),
                                            Pickable::IGNORE,
                                        ));
                                        spawn_pill_button(
                                            ftr,
                                            "Play",
                                            if is_sel { BTN_PLAY } else { BTN_GHOST },
                                            BTN_PLAY_HOVER,
                                            if is_sel {
                                                Color::srgb(0.03, 0.08, 0.07)
                                            } else {
                                                TEXT_PRIMARY
                                            },
                                            UiAction::PlayEntry(idx),
                                            12.0,
                                            12.0,
                                            5.0,
                                            7.0,
                                        );
                                    });
                                });
                            }
                        });
                }
            });

            // ================================================================
            // 3. MODAL OVERLAY (Add Game / Create World)
            // ================================================================
            if launcher.modal != ModalKind::None {
                let (title, subtitle, placeholder_hint, confirm_lbl) = match launcher.modal {
                    ModalKind::AddGame => (
                        "Add a Game",
                        "Pick a discovered game below or type a file/folder path.",
                        "Path (e.g. examples/07_cs_dust_tactical.vsd)",
                        "Add Game",
                    ),
                    ModalKind::CreateWorld => (
                        "Create a New World",
                        "Give your new playable 3D world a name.",
                        "World name (e.g. Sunset Island)",
                        "Create & Add",
                    ),
                    ModalKind::None => unreachable!(),
                };
                let candidates = if launcher.modal == ModalKind::AddGame {
                    launcher.library.discover_unadded_candidates()
                } else {
                    Vec::new()
                };

                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.01, 0.02, 0.05, 0.78)),
                ))
                .with_children(|overlay| {
                    overlay
                        .spawn((
                            Node {
                                width: Val::Px(560.0),
                                flex_direction: FlexDirection::Column,
                                padding: UiRect::all(Val::Px(26.0)),
                                row_gap: Val::Px(14.0),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(16.0)),
                                ..default()
                            },
                            BackgroundColor(BG_SURFACE),
                            BorderColor::all(BORDER_SUBTLE),
                        ))
                        .with_children(|card| {
                            card.spawn((
                                Text::new(title),
                                TextFont {
                                    font_size: FontSize::Px(22.0),
                                    ..default()
                                },
                                TextColor(TEXT_PRIMARY),
                                Pickable::IGNORE,
                            ));
                            card.spawn((
                                Text::new(subtitle),
                                TextFont {
                                    font_size: FontSize::Px(13.0),
                                    ..default()
                                },
                                TextColor(TEXT_SECONDARY),
                                Pickable::IGNORE,
                            ));

                            // Input box
                            card.spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    padding: UiRect::axes(Val::Px(14.0), Val::Px(12.0)),
                                    border: UiRect::all(Val::Px(1.0)),
                                    border_radius: BorderRadius::all(Val::Px(10.0)),
                                    ..default()
                                },
                                BackgroundColor(BG_CANVAS),
                                BorderColor::all(BORDER_ACCENT),
                                Pickable::IGNORE,
                            ))
                            .with_children(|inp| {
                                let (display_text, display_col) = if launcher.input_buffer.is_empty()
                                {
                                    (placeholder_hint.to_string(), TEXT_DIM)
                                } else {
                                    (format!("{}|", launcher.input_buffer), TEXT_PRIMARY)
                                };
                                inp.spawn((
                                    Text::new(display_text),
                                    TextFont {
                                        font_size: FontSize::Px(14.0),
                                        ..default()
                                    },
                                    TextColor(display_col),
                                    Pickable::IGNORE,
                                ));
                            });

                            // Quick-add discovered games
                            if !candidates.is_empty() {
                                card.spawn((
                                    Text::new("Found on your computer (click to add):"),
                                    TextFont {
                                        font_size: FontSize::Px(12.0),
                                        ..default()
                                    },
                                    TextColor(TEXT_SECONDARY),
                                    Pickable::IGNORE,
                                ));
                                card.spawn(Node {
                                    flex_wrap: FlexWrap::Wrap,
                                    column_gap: Val::Px(8.0),
                                    row_gap: Val::Px(8.0),
                                    ..default()
                                })
                                .with_children(|chips| {
                                    for cand in candidates.into_iter().take(6) {
                                        let lbl = format!("+ {}", friendly_candidate_name(&cand));
                                        spawn_pill_button(
                                            chips,
                                            &lbl,
                                            BG_CARD,
                                            BG_CARD_HOVER,
                                            TEXT_PRIMARY,
                                            UiAction::AddCandidate(cand),
                                            13.0,
                                            12.0,
                                            8.0,
                                            8.0,
                                        );
                                    }
                                });
                            }

                            // Modal footer actions
                            card.spawn(Node {
                                width: Val::Percent(100.0),
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                ..default()
                            })
                            .with_children(|row| {
                                if launcher.modal == ModalKind::AddGame {
                                    spawn_pill_button(
                                        row,
                                        "Scan Examples",
                                        BTN_GHOST,
                                        BTN_GHOST_HOVER,
                                        TEXT_SECONDARY,
                                        UiAction::ScanExamples,
                                        13.0,
                                        14.0,
                                        9.0,
                                        8.0,
                                    );
                                } else {
                                    row.spawn(Node::default());
                                }

                                row.spawn(Node {
                                    column_gap: Val::Px(10.0),
                                    ..default()
                                })
                                .with_children(|right_btns| {
                                    spawn_pill_button(
                                        right_btns,
                                        "Cancel",
                                        BTN_GHOST,
                                        BTN_GHOST_HOVER,
                                        TEXT_PRIMARY,
                                        UiAction::CancelModal,
                                        14.0,
                                        16.0,
                                        9.0,
                                        8.0,
                                    );
                                    spawn_pill_button(
                                        right_btns,
                                        confirm_lbl,
                                        BTN_PLAY,
                                        BTN_PLAY_HOVER,
                                        Color::srgb(0.03, 0.08, 0.07),
                                        UiAction::ConfirmModal,
                                        14.0,
                                        18.0,
                                        9.0,
                                        8.0,
                                    );
                                });
                            });
                        });
                });
            }
        });
}

fn spawn_playing_ui(commands: &mut Commands, launcher: &LauncherState, sim: &SimState) {
    let explicit_hud = sim
        .session
        .as_ref()
        .map(|s| !s.game().hud_widgets.is_empty())
        .unwrap_or(false);
    let widgets: Vec<HudWidgetConfig> = if let Some(session) = sim.session.as_ref() {
        let snap = session.snapshot();
        shared_hud::resolve_hud_widgets(session.game(), &snap)
    } else {
        Vec::new()
    };

    let panel_widgets: Vec<&HudWidgetConfig> = widgets
        .iter()
        .filter(|w| !matches!(w.kind, HudWidgetKind::Banner { .. }))
        .collect();
    let banner_widgets: Vec<&HudWidgetConfig> = widgets
        .iter()
        .filter(|w| matches!(w.kind, HudWidgetKind::Banner { .. }))
        .collect();

    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            Pickable::IGNORE,
            UiRoot,
        ))
        .with_children(|root| {
            // Unified Top-Left HUD Card (matches vsdbox-render CPU HUD)
            root.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(14.0),
                    left: Val::Px(14.0),
                    min_width: Val::Px(220.0),
                    max_width: Val::Px(380.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    padding: UiRect::axes(Val::Px(14.0), Val::Px(12.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(12.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.043, 0.063, 0.110, 0.80)),
                BorderColor::all(Color::srgba(0.38, 0.50, 0.72, 0.35)),
                Pickable::IGNORE,
            ))
            .with_children(|hud| {
                // Header row: Game Title + optional Dev Tick
                hud.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        padding: UiRect::bottom(Val::Px(6.0)),
                        border: UiRect::bottom(Val::Px(1.0)),
                        ..default()
                    },
                    BorderColor::all(Color::srgba(0.45, 0.55, 0.72, 0.25)),
                    Pickable::IGNORE,
                ))
                .with_children(|hdr| {
                    let title_str = if sim.game_title.is_empty() {
                        "Loading...".to_string()
                    } else {
                        sim.game_title.clone()
                    };
                    hdr.spawn((
                        Text::new(title_str),
                        TextFont {
                            font_size: FontSize::Px(15.0),
                            ..default()
                        },
                        TextColor(TEXT_PRIMARY),
                        Pickable::IGNORE,
                    ));
                    if launcher.dev_mode {
                        hdr.spawn((
                            Text::new("t=0"),
                            TextFont {
                                font_size: FontSize::Px(11.0),
                                ..default()
                            },
                            TextColor(ACCENT_CYAN),
                            Pickable::IGNORE,
                            HudTickText,
                        ));
                    }
                });

                if let Some(err) = &sim.status_error {
                    hud.spawn((
                        Text::new(err.clone()),
                        TextFont {
                            font_size: FontSize::Px(13.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.98, 0.45, 0.45)),
                        Pickable::IGNORE,
                    ));
                } else {
                    for w in &panel_widgets {
                        let label_txt = if explicit_hud {
                            w.label.clone()
                        } else {
                            humanize_hud_key(&w.label)
                        };
                        let accent = Color::srgb(w.color[0], w.color[1], w.color[2]);

                        match &w.kind {
                            HudWidgetKind::Text => {
                                hud.spawn((
                                    Node {
                                        width: Val::Percent(100.0),
                                        justify_content: JustifyContent::SpaceBetween,
                                        align_items: AlignItems::Center,
                                        column_gap: Val::Px(16.0),
                                        ..default()
                                    },
                                    Pickable::IGNORE,
                                ))
                                .with_children(|row| {
                                    row.spawn((
                                        Text::new(label_txt),
                                        TextFont {
                                            font_size: FontSize::Px(13.0),
                                            ..default()
                                        },
                                        TextColor(accent),
                                        Pickable::IGNORE,
                                    ));
                                    row.spawn((
                                        Text::new("-"),
                                        TextFont {
                                            font_size: FontSize::Px(14.0),
                                            ..default()
                                        },
                                        TextColor(TEXT_PRIMARY),
                                        Pickable::IGNORE,
                                        HudWidgetValueText {
                                            field: w.field.clone(),
                                            kind: HudUpdateKind::Text,
                                        },
                                    ));
                                });
                            }
                            HudWidgetKind::Bar { max } => {
                                hud.spawn((
                                    Node {
                                        width: Val::Percent(100.0),
                                        flex_direction: FlexDirection::Column,
                                        row_gap: Val::Px(4.0),
                                        ..default()
                                    },
                                    Pickable::IGNORE,
                                ))
                                .with_children(|bar_col| {
                                    bar_col
                                        .spawn((
                                            Node {
                                                width: Val::Percent(100.0),
                                                justify_content: JustifyContent::SpaceBetween,
                                                align_items: AlignItems::Center,
                                                ..default()
                                            },
                                            Pickable::IGNORE,
                                        ))
                                        .with_children(|hdr| {
                                            hdr.spawn((
                                                Text::new(label_txt),
                                                TextFont {
                                                    font_size: FontSize::Px(12.0),
                                                    ..default()
                                                },
                                                TextColor(TEXT_SECONDARY),
                                                Pickable::IGNORE,
                                            ));
                                            hdr.spawn((
                                                Text::new(format!("0/{}", *max as i64)),
                                                TextFont {
                                                    font_size: FontSize::Px(12.0),
                                                    ..default()
                                                },
                                                TextColor(TEXT_PRIMARY),
                                                Pickable::IGNORE,
                                                HudWidgetValueText {
                                                    field: w.field.clone(),
                                                    kind: HudUpdateKind::BarReadout { max: *max },
                                                },
                                            ));
                                        });
                                    // Progress bar track
                                    bar_col
                                        .spawn((
                                            Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Px(8.0),
                                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                                overflow: Overflow::clip(),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgba(0.12, 0.16, 0.24, 0.95)),
                                            Pickable::IGNORE,
                                        ))
                                        .with_children(|track| {
                                            track.spawn((
                                                Node {
                                                    width: Val::Percent(0.0),
                                                    height: Val::Percent(100.0),
                                                    border_radius: BorderRadius::all(Val::Px(4.0)),
                                                    ..default()
                                                },
                                                BackgroundColor(accent),
                                                Pickable::IGNORE,
                                                HudBarFill {
                                                    field: w.field.clone(),
                                                    max: *max,
                                                },
                                            ));
                                        });
                                });
                            }
                            HudWidgetKind::Table => {
                                hud.spawn((
                                    Node {
                                        width: Val::Percent(100.0),
                                        flex_direction: FlexDirection::Column,
                                        row_gap: Val::Px(3.0),
                                        padding: UiRect::all(Val::Px(8.0)),
                                        border_radius: BorderRadius::all(Val::Px(8.0)),
                                        ..default()
                                    },
                                    BackgroundColor(Color::srgba(0.09, 0.13, 0.21, 0.80)),
                                    Pickable::IGNORE,
                                ))
                                .with_children(|tbl| {
                                    tbl.spawn((
                                        Text::new(label_txt),
                                        TextFont {
                                            font_size: FontSize::Px(11.0),
                                            ..default()
                                        },
                                        TextColor(accent),
                                        Pickable::IGNORE,
                                    ));
                                    tbl.spawn((
                                        Text::new("-"),
                                        TextFont {
                                            font_size: FontSize::Px(13.0),
                                            ..default()
                                        },
                                        TextColor(TEXT_PRIMARY),
                                        Pickable::IGNORE,
                                        HudWidgetValueText {
                                            field: w.field.clone(),
                                            kind: HudUpdateKind::Table,
                                        },
                                    ));
                                });
                            }
                            HudWidgetKind::Banner { .. } => {}
                        }
                    }
                }
            });

            // Top-Center Banner Stack (for `banner ...` HUD widgets)
            if !banner_widgets.is_empty() {
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(16.0),
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: Val::Px(8.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .with_children(|stack| {
                    for w in banner_widgets {
                        let accent = Color::srgb(w.color[0], w.color[1], w.color[2]);
                        stack
                            .spawn((
                                Node {
                                    display: Display::None,
                                    padding: UiRect::axes(Val::Px(20.0), Val::Px(10.0)),
                                    border: UiRect::all(Val::Px(1.5)),
                                    border_radius: BorderRadius::all(Val::Px(10.0)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.06, 0.09, 0.16, 0.90)),
                                BorderColor::all(accent),
                                Pickable::IGNORE,
                                HudBannerContainer { widget: w.clone() },
                            ))
                            .with_children(|pill| {
                                pill.spawn((
                                    Text::new(w.label.clone()),
                                    TextFont {
                                        font_size: FontSize::Px(18.0),
                                        ..default()
                                    },
                                    TextColor(TEXT_PRIMARY),
                                    Pickable::IGNORE,
                                    HudWidgetValueText {
                                        field: w.field.clone(),
                                        kind: HudUpdateKind::Banner(w.clone()),
                                    },
                                ));
                            });
                    }
                });
            }

            // Top-Right Menu Button (clickable!)
            root.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(14.0),
                    right: Val::Px(14.0),
                    column_gap: Val::Px(8.0),
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|top_r| {
                spawn_pill_button(
                    top_r,
                    "Menu (ESC)",
                    Color::srgba(0.08, 0.12, 0.20, 0.85),
                    BG_CARD_HOVER,
                    TEXT_PRIMARY,
                    UiAction::OpenPauseMenu,
                    13.0,
                    14.0,
                    8.0,
                    9.0,
                );
            });

            // Minimal FPS Crosshair (Pickable::IGNORE so it never blocks clicks)
            if sim.is_fps && !launcher.paused {
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .with_children(|ch| {
                    ch.spawn((
                        Text::new("+"),
                        TextFont {
                            font_size: FontSize::Px(22.0),
                            ..default()
                        },
                        TextColor(Color::srgba(0.25, 0.95, 0.65, 0.85)),
                        Pickable::IGNORE,
                    ));
                });
            }

            // Subtle Bottom Controls Hint
            if !launcher.paused {
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        bottom: Val::Px(14.0),
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .with_children(|bar| {
                    bar.spawn((
                        Node {
                            padding: UiRect::axes(Val::Px(14.0), Val::Px(6.0)),
                            border_radius: BorderRadius::all(Val::Px(99.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.60)),
                        Pickable::IGNORE,
                    ))
                    .with_children(|pill| {
                        pill.spawn((
                            Text::new("WASD Move  •  Space Jump  •  Click Fire  •  Right-Drag Aim  •  C Camera  •  ESC Menu"),
                            TextFont {
                                font_size: FontSize::Px(12.0),
                                ..default()
                            },
                            TextColor(TEXT_SECONDARY),
                            Pickable::IGNORE,
                        ));
                    });
                });
            }

            // Pause Overlay (`ESC`)
            if launcher.paused {
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.02, 0.04, 0.08, 0.72)),
                ))
                .with_children(|ov| {
                    ov.spawn((
                        Node {
                            width: Val::Px(320.0),
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(24.0)),
                            row_gap: Val::Px(10.0),
                            align_items: AlignItems::Stretch,
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: BorderRadius::all(Val::Px(16.0)),
                            ..default()
                        },
                        BackgroundColor(BG_SURFACE),
                        BorderColor::all(BORDER_SUBTLE),
                    ))
                    .with_children(|menu| {
                        menu.spawn((
                            Text::new("Paused"),
                            TextFont {
                                font_size: FontSize::Px(24.0),
                                ..default()
                            },
                            TextColor(TEXT_PRIMARY),
                            Pickable::IGNORE,
                        ));
                        spawn_pill_button(
                            menu,
                            "Resume",
                            BTN_PLAY,
                            BTN_PLAY_HOVER,
                            Color::srgb(0.03, 0.08, 0.07),
                            UiAction::ResumeGame,
                            15.0,
                            16.0,
                            11.0,
                            10.0,
                        );
                        spawn_pill_button(
                            menu,
                            "Restart",
                            BTN_PRIMARY,
                            BTN_PRIMARY_HOVER,
                            TEXT_PRIMARY,
                            UiAction::RestartGame,
                            15.0,
                            16.0,
                            10.0,
                            10.0,
                        );
                        spawn_pill_button(
                            menu,
                            "Switch Camera",
                            BTN_GHOST,
                            BTN_GHOST_HOVER,
                            TEXT_PRIMARY,
                            UiAction::SwitchCamera,
                            15.0,
                            16.0,
                            10.0,
                            10.0,
                        );
                        spawn_pill_button(
                            menu,
                            "Back to Library",
                            BTN_GHOST,
                            BTN_AMBER_HOVER,
                            TEXT_PRIMARY,
                            UiAction::BackToLibrary,
                            15.0,
                            16.0,
                            10.0,
                            10.0,
                        );
                        spawn_pill_button(
                            menu,
                            "Quit",
                            BTN_GHOST,
                            BTN_DANGER_HOVER,
                            TEXT_SECONDARY,
                            UiAction::QuitApp,
                            14.0,
                            16.0,
                            10.0,
                            10.0,
                        );
                    });
                });
            }
        });
}

fn handle_text_input(
    mut key_evr: MessageReader<KeyboardInput>,
    mut launcher: ResMut<LauncherState>,
) {
    if launcher.screen != AppScreen::Library || launcher.modal == ModalKind::None {
        return;
    }
    let mut changed = false;
    for ev in key_evr.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        match &ev.logical_key {
            Key::Backspace => {
                if launcher.input_buffer.pop().is_some() {
                    changed = true;
                }
            }
            Key::Character(s) => {
                for ch in s.chars() {
                    if !ch.is_control() {
                        launcher.input_buffer.push(ch);
                        changed = true;
                    }
                }
            }
            Key::Space => {
                launcher.input_buffer.push(' ');
                changed = true;
            }
            _ => {}
        }
    }
    if changed {
        launcher.ui_dirty = true;
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_ui_buttons(
    mut pending: ResMut<PendingUiActions>,
    mut commands: Commands,
    mut launcher: ResMut<LauncherState>,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut clear_color: ResMut<ClearColor>,
    mut ambient: ResMut<GlobalAmbientLight>,
    mut fog_q: Query<&mut DistanceFog, With<MainCamera>>,
    mut sun_q: Query<&mut DirectionalLight, With<SunLight>>,
    mut fixed_time: ResMut<Time<Fixed>>,
    mut exit: MessageWriter<AppExit>,
) {
    let actions: Vec<UiAction> = pending.0.drain(..).collect();
    for action in actions {
        let mut fog = fog_q.single_mut().ok();
        let mut sun = sun_q.single_mut().ok();
        execute_action(
            action,
            &mut commands,
            &mut launcher,
            &mut sim,
            &mut registry,
            &mut meshes,
            &mut materials,
            &mut images,
            &mut clear_color,
            &mut ambient,
            fog.as_deref_mut(),
            sun.as_deref_mut(),
            &mut fixed_time,
            &mut exit,
        );
    }
}

fn handle_shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    mut launcher: ResMut<LauncherState>,
    mut pending: ResMut<PendingUiActions>,
) {
    match launcher.screen {
        AppScreen::Library => {
            if launcher.modal != ModalKind::None {
                if keys.just_pressed(KeyCode::Escape) {
                    pending.0.push(UiAction::CancelModal);
                } else if keys.just_pressed(KeyCode::Enter) {
                    pending.0.push(UiAction::ConfirmModal);
                }
                return;
            }

            let count = launcher.library.entries.len();
            if count > 0 {
                if keys.just_pressed(KeyCode::ArrowRight) || keys.just_pressed(KeyCode::ArrowDown) {
                    let next = launcher.selected_idx.map(|i| (i + 1) % count).unwrap_or(0);
                    launcher.selected_idx = Some(next);
                    launcher.ui_dirty = true;
                }
                if keys.just_pressed(KeyCode::ArrowLeft) || keys.just_pressed(KeyCode::ArrowUp) {
                    let prev = launcher
                        .selected_idx
                        .map(|i| (i + count - 1) % count)
                        .unwrap_or(0);
                    launcher.selected_idx = Some(prev);
                    launcher.ui_dirty = true;
                }
                if keys.just_pressed(KeyCode::Enter) {
                    pending.0.push(UiAction::PlaySelected);
                }
            }
        }
        AppScreen::Playing => {
            if keys.just_pressed(KeyCode::Escape) {
                launcher.paused = !launcher.paused;
                launcher.ui_dirty = true;
            }
            if !launcher.paused {
                if keys.just_pressed(KeyCode::KeyC) {
                    pending.0.push(UiAction::SwitchCamera);
                }
                if keys.just_pressed(KeyCode::KeyR) {
                    pending.0.push(UiAction::RestartGame);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_action(
    action: UiAction,
    commands: &mut Commands,
    launcher: &mut LauncherState,
    sim: &mut SimState,
    registry: &mut AssetRegistry,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    clear_color: &mut ClearColor,
    ambient: &mut GlobalAmbientLight,
    fog: Option<&mut DistanceFog>,
    sun: Option<&mut DirectionalLight>,
    fixed_time: &mut Time<Fixed>,
    exit: &mut MessageWriter<AppExit>,
) {
    let mut fallback_fog = DistanceFog::default();
    let mut fallback_sun = DirectionalLight::default();
    let fog_ref = fog.unwrap_or(&mut fallback_fog);
    let sun_ref = sun.unwrap_or(&mut fallback_sun);

    match action {
        UiAction::SelectEntry(idx) => {
            if launcher.selected_idx != Some(idx) {
                launcher.selected_idx = Some(idx);
                launcher.ui_dirty = true;
            }
        }
        UiAction::PlayEntry(idx) => {
            launcher.selected_idx = Some(idx);
            if let Some(entry) = launcher.library.entries.get(idx).cloned() {
                launcher.active_file = Some(entry.path.clone());
                launcher.screen = AppScreen::Playing;
                launcher.paused = false;
                let deps = load_game_into_scene(
                    &entry.path,
                    commands,
                    sim,
                    registry,
                    meshes,
                    materials,
                    images,
                    clear_color,
                    ambient,
                    fog_ref,
                    sun_ref,
                    fixed_time,
                )
                .unwrap_or_else(|| vec![entry.path.clone()]);
                launcher.watched_files = snapshot_watched_files(deps);
                launcher.ui_dirty = true;
            }
        }
        UiAction::PlaySelected => {
            if let Some(idx) = launcher.selected_idx {
                if let Some(entry) = launcher.library.entries.get(idx).cloned() {
                    launcher.active_file = Some(entry.path.clone());
                    launcher.screen = AppScreen::Playing;
                    launcher.paused = false;
                    let deps = load_game_into_scene(
                        &entry.path,
                        commands,
                        sim,
                        registry,
                        meshes,
                        materials,
                        images,
                        clear_color,
                        ambient,
                        fog_ref,
                        sun_ref,
                        fixed_time,
                    )
                    .unwrap_or_else(|| vec![entry.path.clone()]);
                    launcher.watched_files = snapshot_watched_files(deps);
                    launcher.ui_dirty = true;
                }
            }
        }
        UiAction::VerifySelected => {
            if let Some(idx) = launcher.selected_idx {
                match launcher.library.verify_entry(idx) {
                    Ok(summary) => launcher.toast = Some(format!("Verified: {}", summary)),
                    Err(e) => launcher.toast = Some(format!("Verify error: {}", e)),
                }
                launcher.ui_dirty = true;
            }
        }
        UiAction::PackSelected => {
            if let Some(idx) = launcher.selected_idx {
                match launcher.library.pack_entry(idx) {
                    Ok(out) => {
                        launcher.toast = Some(format!("Exported package: {}", out.display()));
                    }
                    Err(e) => launcher.toast = Some(format!("Export error: {}", e)),
                }
                launcher.ui_dirty = true;
            }
        }
        UiAction::RemoveSelected => {
            if let Some(idx) = launcher.selected_idx {
                if let Some(rem) = launcher.library.remove_entry(idx) {
                    launcher.toast = Some(format!("Removed '{}' from your library", rem.title));
                    if launcher.library.entries.is_empty() {
                        launcher.selected_idx = None;
                    } else {
                        launcher.selected_idx = Some(idx.min(launcher.library.entries.len() - 1));
                    }
                    launcher.ui_dirty = true;
                }
            }
        }
        UiAction::ToggleDevMode => {
            launcher.dev_mode = !launcher.dev_mode;
            launcher.ui_dirty = true;
        }
        UiAction::OpenAddModal => {
            launcher.modal = ModalKind::AddGame;
            launcher.input_buffer.clear();
            launcher.ui_dirty = true;
        }
        UiAction::OpenCreateModal => {
            launcher.modal = ModalKind::CreateWorld;
            launcher.input_buffer.clear();
            launcher.ui_dirty = true;
        }
        UiAction::ScanExamples => {
            let added = launcher.library.scan_directory(&PathBuf::from("examples"));
            let _ = launcher.library.save();
            if launcher.selected_idx.is_none() && !launcher.library.entries.is_empty() {
                launcher.selected_idx = Some(0);
            }
            launcher.modal = ModalKind::None;
            launcher.toast = Some(if added > 0 {
                format!("Added {} game(s) to your library", added)
            } else {
                "All example games are already in your library".to_string()
            });
            launcher.ui_dirty = true;
        }
        UiAction::AddCandidate(path) => {
            match launcher.library.add_path(&path) {
                Ok((_, idx)) => {
                    let title = launcher.library.entries[idx].title.clone();
                    launcher.selected_idx = Some(idx);
                    launcher.modal = ModalKind::None;
                    launcher.toast = Some(format!("Added '{}'", title));
                }
                Err(e) => launcher.toast = Some(e),
            }
            launcher.ui_dirty = true;
        }
        UiAction::ConfirmModal => {
            let text = launcher.input_buffer.trim().to_string();
            match launcher.modal {
                ModalKind::AddGame => match launcher.library.add_path(&PathBuf::from(&text)) {
                    Ok((cnt, idx)) => {
                        let title = launcher.library.entries[idx].title.clone();
                        launcher.selected_idx = Some(idx);
                        launcher.modal = ModalKind::None;
                        launcher.toast = Some(if cnt > 1 {
                            format!("Added {} games to your library", cnt)
                        } else {
                            format!("Added '{}'", title)
                        });
                    }
                    Err(e) => launcher.toast = Some(e),
                },
                ModalKind::CreateWorld => match launcher.library.create_new_mod(&text) {
                    Ok(idx) => {
                        let title = launcher.library.entries[idx].title.clone();
                        launcher.selected_idx = Some(idx);
                        launcher.modal = ModalKind::None;
                        launcher.toast = Some(format!("Created '{}' — ready to play!", title));
                    }
                    Err(e) => launcher.toast = Some(e),
                },
                ModalKind::None => {}
            }
            launcher.ui_dirty = true;
        }
        UiAction::CancelModal => {
            if launcher.modal != ModalKind::None {
                launcher.modal = ModalKind::None;
                launcher.ui_dirty = true;
            }
        }
        UiAction::DismissToast => {
            launcher.toast = None;
            launcher.ui_dirty = true;
        }
        UiAction::OpenPauseMenu => {
            launcher.paused = true;
            launcher.ui_dirty = true;
        }
        UiAction::ResumeGame => {
            launcher.paused = false;
            launcher.ui_dirty = true;
        }
        UiAction::RestartGame => {
            if let Some(file) = launcher.active_file.clone() {
                launcher.paused = false;
                if let Some(deps) = load_game_into_scene(
                    &file,
                    commands,
                    sim,
                    registry,
                    meshes,
                    materials,
                    images,
                    clear_color,
                    ambient,
                    fog_ref,
                    sun_ref,
                    fixed_time,
                ) {
                    launcher.watched_files = snapshot_watched_files(deps);
                }
                launcher.ui_dirty = true;
            }
        }
        UiAction::SwitchCamera => {
            let cam_count = sim
                .session
                .as_ref()
                .map(|s| s.game().cameras.len() + 1)
                .unwrap_or(1);
            sim.camera_idx = (sim.camera_idx + 1) % cam_count.max(1);
            launcher.paused = false;
            launcher.ui_dirty = true;
        }
        UiAction::BackToLibrary => {
            clear_active_scene(commands, sim, registry, clear_color);
            launcher.screen = AppScreen::Library;
            launcher.paused = false;
            launcher.ui_dirty = true;
        }
        UiAction::QuitApp => {
            exit.write(AppExit::Success);
        }
    }
}

// ============================================================================
// SIMULATION, FPS AIMING, HOT-RELOAD & CAMERA
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn poll_hot_reload(
    time: Res<Time>,
    mut launcher: ResMut<LauncherState>,
    mut commands: Commands,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut clear_color: ResMut<ClearColor>,
    mut ambient: ResMut<GlobalAmbientLight>,
    mut fog_q: Query<&mut DistanceFog, With<MainCamera>>,
    mut sun_q: Query<&mut DirectionalLight, With<SunLight>>,
    mut fixed_time: ResMut<Time<Fixed>>,
) {
    if launcher.screen != AppScreen::Playing || !launcher.watch {
        return;
    }
    if !launcher.watch_timer.tick(time.delta()).just_finished() {
        return;
    }
    let Some(file) = launcher.active_file.clone() else {
        return;
    };

    if launcher.watched_files.is_empty() {
        launcher.watched_files = snapshot_watched_files(vec![file.clone()]);
    }

    let mut changed = false;
    for (watched_path, prev_mtime) in &mut launcher.watched_files {
        let cur_mtime = std::fs::metadata(watched_path)
            .and_then(|m| m.modified())
            .ok();
        if *prev_mtime != cur_mtime {
            *prev_mtime = cur_mtime;
            changed = true;
        }
    }

    if changed {
        let mut fallback_fog = DistanceFog::default();
        let mut fallback_sun = DirectionalLight::default();
        let mut fog = fog_q.single_mut().ok();
        let mut sun = sun_q.single_mut().ok();
        if let Some(deps) = load_game_into_scene(
            &file,
            &mut commands,
            &mut sim,
            &mut registry,
            &mut meshes,
            &mut materials,
            &mut images,
            &mut clear_color,
            &mut ambient,
            fog.as_deref_mut().unwrap_or(&mut fallback_fog),
            sun.as_deref_mut().unwrap_or(&mut fallback_sun),
            &mut fixed_time,
        ) {
            launcher.watched_files = snapshot_watched_files(deps);
        }
    }
}

fn update_fps_look(
    launcher: Res<LauncherState>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    mut sim: ResMut<SimState>,
) {
    if launcher.screen != AppScreen::Playing || launcher.paused {
        return;
    }
    if keys.pressed(KeyCode::ArrowLeft) {
        sim.yaw += 0.04;
    }
    if keys.pressed(KeyCode::ArrowRight) {
        sim.yaw -= 0.04;
    }
    // Hold right mouse button for smooth 360-degree FPS mouse aiming
    if mouse.pressed(MouseButton::Right) && motion.delta != Vec2::ZERO {
        sim.yaw -= motion.delta.x * 0.0045;
        sim.pitch = (sim.pitch - motion.delta.y * 0.0035).clamp(-0.85, 0.85);
    }
}

fn step_simulation_and_sync(
    launcher: Res<LauncherState>,
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut visuals: Query<(&mut Transform, &mut Visibility, &SimVisualEntity)>,
) {
    if launcher.screen != AppScreen::Playing || launcher.paused {
        return;
    }
    let mut frame = InputFrame::default();
    if keys.pressed(KeyCode::KeyW) || keys.pressed(KeyCode::ArrowUp) {
        frame.move_z += 1.0;
    }
    if keys.pressed(KeyCode::KeyS) || keys.pressed(KeyCode::ArrowDown) {
        frame.move_z -= 1.0;
    }
    if keys.pressed(KeyCode::KeyD) || (!sim.is_fps && keys.pressed(KeyCode::ArrowRight)) {
        frame.move_x += 1.0;
    }
    if keys.pressed(KeyCode::KeyA) || (!sim.is_fps && keys.pressed(KeyCode::ArrowLeft)) {
        frame.move_x -= 1.0;
    }
    frame.jump = keys.pressed(KeyCode::Space);
    frame.use_btn = keys.pressed(KeyCode::KeyE);
    frame.fire = keys.pressed(KeyCode::KeyF) || mouse.pressed(MouseButton::Left);
    frame.alt = keys.pressed(KeyCode::KeyQ);
    frame.look_yaw = sim.yaw;
    frame.look_pitch = sim.pitch;

    let snap = {
        let Some(session) = sim.session.as_mut() else {
            return;
        };
        if let Err(err) = session.step(&frame) {
            sim.status_error = Some(format!("Game paused: {}", err.details));
            return;
        }
        session.snapshot()
    };

    let hide_fps_player = sim.is_fps && sim.camera_idx == 0;
    let mut alive = HashSet::with_capacity(snap.entities.len());
    for ent in &snap.entities {
        alive.insert(ent.entity_id);
        let pos = Vec3::from_array(ent.position);
        let rot = Quat::from_xyzw(
            ent.rotation[0],
            ent.rotation[1],
            ent.rotation[2],
            ent.rotation[3],
        );
        let target_vis = if ent.is_player && hide_fps_player {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };

        if let Some(&bevy_ent) = registry.spawned.get(&ent.entity_id) {
            if let Ok((mut tf, mut vis, _)) = visuals.get_mut(bevy_ent) {
                tf.translation = pos;
                tf.rotation = rot;
                *vis = target_vis;
            }
        } else {
            let visual = match &ent.part_name {
                Some(name) => registry.part_meshes.get(name).cloned(),
                None if ent.is_player => registry.player_mesh.clone(),
                None => None,
            };
            if let Some(subs) = visual {
                if subs.len() == 1 {
                    let (mesh_h, mat_h) = subs[0].clone();
                    let bevy_ent = commands
                        .spawn((
                            Mesh3d(mesh_h),
                            MeshMaterial3d(mat_h),
                            Transform::from_translation(pos).with_rotation(rot),
                            target_vis,
                            SimVisualEntity,
                        ))
                        .id();
                    registry.spawned.insert(ent.entity_id, bevy_ent);
                } else if !subs.is_empty() {
                    let parent = commands
                        .spawn((
                            Transform::from_translation(pos).with_rotation(rot),
                            target_vis,
                            SimVisualEntity,
                        ))
                        .with_children(|cb| {
                            for (mesh_h, mat_h) in subs {
                                cb.spawn((Mesh3d(mesh_h), MeshMaterial3d(mat_h)));
                            }
                        })
                        .id();
                    registry.spawned.insert(ent.entity_id, parent);
                }
            }
        }
    }

    let stale: Vec<u32> = registry
        .spawned
        .keys()
        .copied()
        .filter(|id| !alive.contains(id))
        .collect();
    for id in stale {
        if let Some(bevy_ent) = registry.spawned.remove(&id) {
            commands.entity(bevy_ent).despawn();
        }
    }
}

fn set_camera_projection(proj: &mut Projection, ortho: Option<f32>, fov_deg: f32) {
    match ortho {
        Some(vh) => {
            let needs_update = match proj {
                Projection::Orthographic(o) => match o.scaling_mode {
                    ScalingMode::FixedVertical { viewport_height } => {
                        (viewport_height - vh).abs() > 1e-3
                    }
                    _ => true,
                },
                _ => true,
            };
            if needs_update {
                *proj = Projection::Orthographic(OrthographicProjection {
                    scaling_mode: ScalingMode::FixedVertical { viewport_height: vh },
                    ..OrthographicProjection::default_3d()
                });
            }
        }
        None => {
            let fov_rad = fov_deg.clamp(15.0, 120.0).to_radians();
            let needs_update = match proj {
                Projection::Perspective(p) => (p.fov - fov_rad).abs() > 1e-3,
                _ => true,
            };
            if needs_update {
                *proj = Projection::Perspective(PerspectiveProjection {
                    fov: fov_rad,
                    ..default()
                });
            }
        }
    }
}

fn update_camera(
    launcher: Res<LauncherState>,
    sim: Res<SimState>,
    mut cam_q: Query<(&mut Transform, &mut Projection), With<MainCamera>>,
) {
    if launcher.screen != AppScreen::Playing {
        return;
    }
    let Some(session) = sim.session.as_ref() else {
        return;
    };
    let Ok((mut cam_tf, mut cam_proj)) = cam_q.single_mut() else {
        return;
    };
    let game: &CompiledGame = session.game();
    let snap = session.snapshot();

    if sim.camera_idx == 0 {
        if let (Some(pl), Some((p_pos, p_rot))) = (&game.player, snap.player_pose) {
            let pos = Vec3::from_array(p_pos);
            let rot = Quat::from_xyzw(p_rot[0], p_rot[1], p_rot[2], p_rot[3]);
            match pl.mode {
                PlayerMode::Fps => {
                    set_camera_projection(&mut cam_proj, None, 65.0);
                    let eye = pos + Vec3::new(0.0, pl.height * 0.38, 0.0);
                    let look_rot = Quat::from_euler(EulerRot::YXZ, sim.yaw, sim.pitch, 0.0);
                    *cam_tf = Transform::from_translation(eye).with_rotation(look_rot);
                    return;
                }
                PlayerMode::Tps => {
                    set_camera_projection(&mut cam_proj, None, 55.0);
                    let offset = Vec3::new(0.0, 3.0, 6.5);
                    *cam_tf = Transform::from_translation(pos + offset)
                        .looking_at(pos + Vec3::Y, Vec3::Y);
                    return;
                }
                PlayerMode::Vehicle { .. } => {
                    set_camera_projection(&mut cam_proj, None, 55.0);
                    let back = rot * Vec3::new(0.0, 3.2, 8.5);
                    *cam_tf = Transform::from_translation(pos + back)
                        .looking_at(pos + Vec3::Y * 0.8, Vec3::Y);
                    return;
                }
                PlayerMode::Side2D => {
                    let vh = game.cameras.first().and_then(|c| c.ortho).unwrap_or(12.0);
                    set_camera_projection(&mut cam_proj, Some(vh), 55.0);
                    let focus = Vec3::new(pos.x, pos.y + 1.2, 0.0);
                    *cam_tf = Transform::from_xyz(focus.x, focus.y, 24.0)
                        .looking_at(focus, Vec3::Y);
                    return;
                }
                PlayerMode::TopDown2D => {
                    let vh = game.cameras.first().and_then(|c| c.ortho).unwrap_or(14.0);
                    set_camera_projection(&mut cam_proj, Some(vh), 55.0);
                    let focus = Vec3::new(pos.x, pos.y, 0.0);
                    *cam_tf = Transform::from_xyz(focus.x, focus.y, 24.0)
                        .looking_at(focus, Vec3::Y);
                    return;
                }
            }
        }
    }

    let named_idx = sim.camera_idx.saturating_sub(1);
    if let Some(cam_cfg) = game.cameras.get(named_idx).or_else(|| game.cameras.first()) {
        let active = vsdbox_render::apply_camera_follow(cam_cfg, &snap);
        set_camera_projection(&mut cam_proj, active.ortho, active.fov);
        *cam_tf = Transform::from_xyz(active.at.x, active.at.y, active.at.z)
            .looking_at(Vec3::new(active.look.x, active.look.y, active.look.z), Vec3::Y);
    }
}

fn update_hud(
    launcher: Res<LauncherState>,
    sim: Res<SimState>,
    mut tick_q: Query<&mut Text, (With<HudTickText>, Without<HudWidgetValueText>)>,
    mut val_q: Query<(&HudWidgetValueText, &mut Text)>,
    mut bar_q: Query<(&HudBarFill, &mut Node), Without<HudBannerContainer>>,
    mut banner_q: Query<(&HudBannerContainer, &mut Node)>,
) {
    if launcher.screen != AppScreen::Playing {
        return;
    }
    let Some(session) = sim.session.as_ref() else {
        return;
    };
    let snap = session.snapshot();

    for mut txt in &mut tick_q {
        txt.0 = format!("t={}", snap.tick);
    }

    for (widget_txt, mut txt) in &mut val_q {
        let val = snap.hud.get(&widget_txt.field);
        match &widget_txt.kind {
            HudUpdateKind::Text | HudUpdateKind::Table => {
                txt.0 = val
                    .map(shared_hud::format_telemetry_scalar)
                    .unwrap_or_else(|| "-".to_string());
            }
            HudUpdateKind::BarReadout { max } => {
                let cur = val.map(shared_hud::telemetry_as_f32).unwrap_or(0.0);
                let c_str = if (cur - cur.round()).abs() < 1e-2 {
                    format!("{}", cur.round() as i64)
                } else {
                    format!("{:.1}", cur)
                };
                let m_str = if (*max - max.round()).abs() < 1e-2 {
                    format!("{}", max.round() as i64)
                } else {
                    format!("{:.1}", max)
                };
                txt.0 = format!("{}/{}", c_str, m_str);
            }
            HudUpdateKind::Banner(cfg) => {
                if let Some(banner_txt) = shared_hud::eval_banner_text(cfg, val) {
                    txt.0 = banner_txt;
                }
            }
        }
    }

    for (bar, mut node) in &mut bar_q {
        let cur = snap
            .hud
            .get(&bar.field)
            .map(shared_hud::telemetry_as_f32)
            .unwrap_or(0.0);
        let pct = if bar.max > 0.0 {
            ((cur / bar.max).clamp(0.0, 1.0)) * 100.0
        } else {
            0.0
        };
        node.width = Val::Percent(pct);
    }

    for (banner, mut node) in &mut banner_q {
        let val = snap.hud.get(&banner.widget.field);
        let visible = shared_hud::eval_banner_text(&banner.widget, val).is_some();
        node.display = if visible { Display::Flex } else { Display::None };
    }
}

// ============================================================================
// MULTI-MATERIAL MESH & PROCEDURAL PBR TEXTURE BAKING
// ============================================================================

fn build_part_submeshes(
    gm: &GeomMesh,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Vec<(Handle<Mesh>, Handle<StandardMaterial>)> {
    let palette = gm.material_palette();
    let mut buckets: Vec<Vec<[u32; 3]>> = vec![Vec::new(); palette.len()];
    for (ti, &tri) in gm.triangles.iter().enumerate() {
        let mi = (gm.tri_materials.get(ti).copied().unwrap_or(0) as usize).min(palette.len() - 1);
        buckets[mi].push(tri);
    }

    let mut out = Vec::new();
    for (mi, tris) in buckets.into_iter().enumerate() {
        if tris.is_empty() {
            continue;
        }
        let m = &palette[mi];
        let bevy_mesh = tris_to_bevy_mesh(&gm.positions, &tris, m.pattern_scale);
        let mesh_h = meshes.add(bevy_mesh);
        let mat_h = materials.add(build_standard_material(m, images));
        out.push((mesh_h, mat_h));
    }
    out
}

fn build_standard_material(m: &Material, images: &mut Assets<Image>) -> StandardMaterial {
    let alpha_mode = if m.opacity < 0.99 {
        AlphaMode::Blend
    } else {
        AlphaMode::Opaque
    };
    let (base_tex, emissive_tex) = if m.pattern != SurfacePattern::Solid {
        let (albedo_img, em_img) = bake_pattern_textures(m.pattern);
        (
            Some(images.add(albedo_img)),
            em_img.map(|img| images.add(img)),
        )
    } else {
        (None, None)
    };
    let emissive_color = if emissive_tex.is_some() {
        LinearRgba::rgb(1.35, 1.35, 1.35)
    } else {
        LinearRgba::rgb(
            m.color[0] * m.emissive * 1.35,
            m.color[1] * m.emissive * 1.35,
            m.color[2] * m.emissive * 1.35,
        )
    };
    StandardMaterial {
        base_color: Color::srgba(m.color[0], m.color[1], m.color[2], m.opacity),
        base_color_texture: base_tex,
        metallic: m.metallic,
        perceptual_roughness: m.roughness.clamp(0.08, 1.0),
        emissive: emissive_color,
        emissive_texture: emissive_tex,
        alpha_mode,
        ..default()
    }
}

fn tris_to_bevy_mesh(positions_src: &[[f32; 3]], tris: &[[u32; 3]], uv_scale: f32) -> Mesh {
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(tris.len() * 3);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(tris.len() * 3);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(tris.len() * 3);
    let mut indices: Vec<u32> = Vec::with_capacity(tris.len() * 3);
    let sc = uv_scale.max(0.05) * 0.25;

    for &[i0, i1, i2] in tris {
        let p0 = Vec3::from_array(positions_src[i0 as usize]);
        let p1 = Vec3::from_array(positions_src[i1 as usize]);
        let p2 = Vec3::from_array(positions_src[i2 as usize]);
        let n = (p1 - p0).cross(p2 - p0).normalize_or_zero();
        let n_arr = n.to_array();
        let base = positions.len() as u32;

        let ax = n.x.abs();
        let ay = n.y.abs();
        let az = n.z.abs();
        let proj = |p: Vec3| -> [f32; 2] {
            if ay >= ax && ay >= az {
                [p.x * sc, p.z * sc]
            } else if ax >= az {
                [p.z * sc, p.y * sc]
            } else {
                [p.x * sc, p.y * sc]
            }
        };

        for p in [p0, p1, p2] {
            positions.push(p.to_array());
            normals.push(n_arr);
            uvs.push(proj(p));
        }
        indices.push(base);
        indices.push(base + 1);
        indices.push(base + 2);
    }

    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

fn make_repeating_rgba_image(size: u32, data: Vec<u8>) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        ..default()
    });
    img
}

fn hash2(x: i32, y: i32) -> f32 {
    let mut n = (x.wrapping_mul(374761393)).wrapping_add(y.wrapping_mul(668265263)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    n ^= n >> 16;
    (n as f32) / (u32::MAX as f32)
}

fn bake_pattern_textures(pattern: SurfacePattern) -> (Image, Option<Image>) {
    const S: u32 = 256;
    let mut albedo = vec![255u8; (S * S * 4) as usize];
    let mut emissive = if matches!(pattern, SurfacePattern::Windows | SurfacePattern::Grid) {
        Some(vec![0u8; (S * S * 4) as usize])
    } else {
        None
    };

    for y in 0..S {
        for x in 0..S {
            let u = x as f32 / S as f32;
            let v = y as f32 / S as f32;
            let idx = ((y * S + x) * 4) as usize;
            let (mut r, mut g, mut b) = (1.0f32, 1.0f32, 1.0f32);
            let mut em = [0.0f32; 3];

            match pattern {
                SurfacePattern::Asphalt => {
                    let h = hash2(x as i32, y as i32);
                    let f = 0.72 + 0.36 * h;
                    r = f;
                    g = f;
                    b = f;
                }
                SurfacePattern::Grid => {
                    let fx = (u * 4.0).fract();
                    let fy = (v * 4.0).fract();
                    let d = fx.min(1.0 - fx).min(fy.min(1.0 - fy));
                    if d < 0.04 {
                        em = [0.2, 0.85, 1.0];
                    } else {
                        r = 0.72;
                        g = 0.72;
                        b = 0.78;
                    }
                }
                SurfacePattern::Windows => {
                    let cx = (u * 8.0).floor() as i32;
                    let cy = (v * 8.0).floor() as i32;
                    let fx = (u * 8.0).fract();
                    let fy = (v * 8.0).fract();
                    if fx > 0.16 && fx < 0.84 && fy > 0.22 && fy < 0.78 {
                        let h = hash2(cx, cy);
                        if h > 0.62 {
                            em = if h > 0.88 {
                                [1.0, 0.28, 0.68]
                            } else if h > 0.75 {
                                [0.22, 0.88, 1.0]
                            } else {
                                [1.0, 0.78, 0.35]
                            };
                            r = 0.9;
                            g = 0.9;
                            b = 0.95;
                        } else {
                            r = 0.45;
                            g = 0.48;
                            b = 0.55;
                        }
                    } else {
                        r = 0.78;
                        g = 0.80;
                        b = 0.85;
                    }
                }
                SurfacePattern::BrushedMetal => {
                    let s = hash2((x / 8) as i32, y as i32);
                    let seam = (u * 2.0).fract() < 0.02 || (v * 2.0).fract() < 0.02;
                    let f = if seam { 0.55 } else { 0.84 + 0.22 * s };
                    r = f;
                    g = f;
                    b = f;
                }
                SurfacePattern::Carbon => {
                    let w = (((x / 4) + (y / 4)) & 1) == 0;
                    let f = if w { 1.0 } else { 0.62 };
                    r = f;
                    g = f;
                    b = f;
                }
                SurfacePattern::Checker => {
                    let w = (((x / 32) + (y / 32)) & 1) == 0;
                    let f = if w { 1.0 } else { 0.38 };
                    r = f;
                    g = f;
                    b = f;
                }
                SurfacePattern::Concrete => {
                    let h = hash2((x / 2) as i32, (y / 2) as i32);
                    let seam = (u * 2.0).fract() < 0.015 || (v * 2.0).fract() < 0.015;
                    let f = if seam { 0.65 } else { 0.80 + 0.24 * h };
                    r = f;
                    g = f;
                    b = f;
                }
                SurfacePattern::Hex => {
                    let hx = u * 6.0;
                    let hy = v * 6.0;
                    let row = (hy * 1.1547).floor();
                    let rx = (hx + if (row as i32 & 1) != 0 { 0.5 } else { 0.0 }).fract() - 0.5;
                    let ry = (hy * 1.1547).fract() - 0.5;
                    let d = (rx.abs() * 1.15 + ry.abs() * 0.65).max(rx.abs());
                    let f = if d > 0.44 { 0.48 } else { 0.96 };
                    r = f;
                    g = f;
                    b = f;
                }
                SurfacePattern::Solid => {}
            }

            albedo[idx] = (r.clamp(0.0, 1.0) * 255.0) as u8;
            albedo[idx + 1] = (g.clamp(0.0, 1.0) * 255.0) as u8;
            albedo[idx + 2] = (b.clamp(0.0, 1.0) * 255.0) as u8;
            albedo[idx + 3] = 255;

            if let Some(ref mut ebuf) = emissive {
                ebuf[idx] = (em[0].clamp(0.0, 1.0) * 255.0) as u8;
                ebuf[idx + 1] = (em[1].clamp(0.0, 1.0) * 255.0) as u8;
                ebuf[idx + 2] = (em[2].clamp(0.0, 1.0) * 255.0) as u8;
                ebuf[idx + 3] = 255;
            }
        }
    }

    (
        make_repeating_rgba_image(S, albedo),
        emissive.map(|buf| make_repeating_rgba_image(S, buf)),
    )
}
