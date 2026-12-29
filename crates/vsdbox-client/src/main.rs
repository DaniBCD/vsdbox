mod audio;
mod library;

use bevy::anti_alias::fxaa::Fxaa;
use bevy::app::AppExit;
use bevy::asset::RenderAssetUsages;
use bevy::camera::{Hdr, ScalingMode};
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::input::ButtonState;
use bevy::light::{
    CascadeShadowConfigBuilder, EnvironmentMapLight, GeneratedEnvironmentMapLight,
    GlobalAmbientLight, Skybox,
};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::{DistanceFog, FogFalloff, ScreenSpaceAmbientOcclusion};
use bevy::picking::events::{PointerClick, PointerEnter, PointerLeave};
use bevy::picking::Pickable;
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};
use clap::Parser;
use library::{EntryKind, GameLibrary, HighScoreStore, LibraryEntry};
use std::collections::{HashMap, HashSet};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use vsdbox_abi::InputFrame;
use vsdbox_dsl::ir::{CompiledGame, HudWidgetConfig, HudWidgetKind, PlayerMode, VisualAnim};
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
    high_scores: HighScoreStore,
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
    player_mode: Option<PlayerMode>,
    show_crosshair: bool,
    viewmodel_recoil: f32,
    viewmodel_bob: f32,
    cam_initialized: bool,
}

#[derive(Clone, Copy)]
enum LivingMatKind {
    Water,
    EmissivePulse,
}

#[derive(Resource, Default)]
struct AssetRegistry {
    cam_ent: Option<Entity>,
    viewmodel_ent: Option<Entity>,
    active_sky: String,
    active_weather: String,
    part_meshes: HashMap<String, Vec<(Handle<Mesh>, Handle<StandardMaterial>)>>,
    rig_limbs: HashMap<
        String,
        Vec<(
            vsdbox_geom::rig::LimbKind,
            Vec3,
            Vec<(Handle<Mesh>, Handle<StandardMaterial>)>,
        )>,
    >,
    rig_has_weapon: HashMap<String, bool>,
    player_mesh: Option<Vec<(Handle<Mesh>, Handle<StandardMaterial>)>>,
    prefab_anims: HashMap<u32, VisualAnim>,
    prefab_trails: HashMap<u32, [f32; 3]>,
    last_trail_pos: HashMap<u32, Vec3>,
    /// Compact emissive parts `(color, emissive_strength, local_center)` eligible for dynamic point lights.
    emissive_parts: HashMap<String, ([f32; 3], f32, Vec3)>,
    living_materials: Vec<(Handle<StandardMaterial>, LivingMatKind, LinearRgba)>,
    spawned: HashMap<u32, Entity>,
    spawned_rig_limbs: HashMap<u32, Vec<(vsdbox_geom::rig::LimbKind, Vec3, Entity)>>,
    spawned_lights: Vec<Entity>,
    dynamic_lights: Vec<Entity>,
    vfx_entities: Vec<Entity>,
    weather_entities: Vec<Entity>,
    floating_text_entities: Vec<Entity>,
    healthbar_entities: HashMap<u32, (Entity, Entity)>,
    latest_healthbars: Vec<vsdbox_sim::HealthbarSnapshot>,
    vfx_sphere: Option<Handle<Mesh>>,
    vfx_ring: Option<Handle<Mesh>>,
    weather_mesh: Option<Handle<Mesh>>,
}

#[derive(Resource)]
struct AudioResource(audio::ProceduralAudio);

#[derive(Resource, Default)]
struct HitstopState {
    time_left: f32,
}

#[derive(Component)]
struct FloatingTextPopup {
    world_pos: Vec3,
    age: f32,
    max_age: f32,
}

#[derive(Component)]
struct HealthbarFrameUi;

#[derive(Component)]
struct HealthbarFillUi;

#[derive(Component)]
struct FpsViewmodel;

#[derive(Component)]
struct DialogueBoxUi;

#[derive(Component)]
struct DialogueSpeakerText;

#[derive(Component)]
struct DialogueBodyText;

#[derive(Component)]
struct ToastBoxUi;

#[derive(Component)]
struct ToastBodyText;

#[derive(Resource, Default)]
struct CameraShakeState {
    intensity: f32,
    time_left: f32,
    total_dur: f32,
    phase: f32,
}

#[derive(Component)]
struct VfxParticle {
    vel: Vec3,
    gravity: f32,
    age: f32,
    max_age: f32,
    start_scale: f32,
    end_scale: f32,
    is_ring: bool,
}

#[derive(Component)]
struct VfxFlashLight {
    age: f32,
    max_age: f32,
    peak_intensity: f32,
}

#[derive(Component)]
struct AmbientWeatherParticle {
    vel: Vec3,
    offset: Vec3,
    phase: f32,
    is_rain: bool,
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
            high_scores: HighScoreStore::load_or_init(),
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
            player_mode: None,
            show_crosshair: false,
            viewmodel_recoil: 0.0,
            viewmodel_bob: 0.0,
            cam_initialized: false,
        })
        .init_resource::<AssetRegistry>()
        .insert_resource(AudioResource(audio::ProceduralAudio::new(
            GameLibrary::default_root_dir(),
        )))
        .init_resource::<HitstopState>()
        .init_resource::<CameraShakeState>()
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
                (update_camera, update_vfx_and_atmosphere).chain(),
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

    // Shared lightweight meshes for real-time VFX bursts and ambient weather
    registry.vfx_sphere = Some(meshes.add(Sphere::new(0.5).mesh().ico(1).unwrap()));
    registry.vfx_ring = Some(meshes.add(Torus::new(0.82, 1.0)));
    registry.weather_mesh = Some(meshes.add(Cuboid::new(0.035, 0.42, 0.035)));

    // Sleek procedural FPS 3D weapon viewmodel materials
    let vm_body_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.14, 0.16, 0.20),
        metallic: 0.72,
        perceptual_roughness: 0.32,
        ..default()
    });
    let vm_barrel_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.24, 0.27, 0.32),
        metallic: 0.88,
        perceptual_roughness: 0.22,
        ..default()
    });
    let vm_accent_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.18, 0.88, 0.96),
        emissive: LinearRgba::rgb(0.35, 2.2, 2.5),
        unlit: true,
        ..default()
    });
    let vm_body_mesh = meshes.add(Cuboid::new(0.085, 0.11, 0.42));
    let vm_barrel_mesh = meshes.add(Cuboid::new(0.036, 0.036, 0.34));
    let vm_rail_mesh = meshes.add(Cuboid::new(0.022, 0.016, 0.30));
    let vm_grip_mesh = meshes.add(Cuboid::new(0.055, 0.14, 0.075));

    // HDR + AcesFitted tonemapping + Bloom + SSAO + FXAA (no LUT assets required; cross-platform).
    let mut vm_ent = Entity::PLACEHOLDER;
    let cam_ent = commands
        .spawn((
            Camera3d::default(),
            Hdr,
            Tonemapping::AcesFitted,
            Bloom::NATURAL,
            Msaa::Off,
            DepthPrepass,
            NormalPrepass,
            ScreenSpaceAmbientOcclusion::default(),
            Fxaa::default(),
            DistanceFog {
                color: Color::srgba(0.45, 0.68, 0.90, 1.0),
                falloff: FogFalloff::from_visibility(180.0),
                ..default()
            },
            Transform::from_xyz(16.0, 12.0, 16.0).looking_at(Vec3::ZERO, Vec3::Y),
            MainCamera,
        ))
        .with_children(|cb| {
            vm_ent = cb
                .spawn((
                    Transform::from_xyz(0.26, -0.23, -0.46),
                    Visibility::Hidden,
                    FpsViewmodel,
                ))
                .with_children(|gun| {
                    gun.spawn((
                        Mesh3d(vm_body_mesh),
                        MeshMaterial3d(vm_body_mat.clone()),
                        Transform::from_xyz(0.0, 0.0, 0.0),
                    ));
                    gun.spawn((
                        Mesh3d(vm_barrel_mesh),
                        MeshMaterial3d(vm_barrel_mat),
                        Transform::from_xyz(0.0, 0.026, -0.28),
                    ));
                    gun.spawn((
                        Mesh3d(vm_rail_mesh),
                        MeshMaterial3d(vm_accent_mat),
                        Transform::from_xyz(0.0, 0.062, -0.04),
                    ));
                    gun.spawn((
                        Mesh3d(vm_grip_mesh),
                        MeshMaterial3d(vm_body_mat),
                        Transform::from_xyz(0.0, -0.095, 0.08)
                            .with_rotation(Quat::from_rotation_x(0.28)),
                    ));
                })
                .id();
        })
        .id();
    registry.cam_ent = Some(cam_ent);
    registry.viewmodel_ent = Some(vm_ent);

    let sun_ent = commands
        .spawn((
            DirectionalLight {
                illuminance: 12_000.0,
                shadow_maps_enabled: true,
                ..default()
            },
            CascadeShadowConfigBuilder {
                num_cascades: 4,
                first_cascade_far_bound: 8.0,
                maximum_distance: 140.0,
                ..default()
            }
            .build(),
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

/// Build a procedural 64x64x6 HDR-ready sky cubemap matching `sky` for both `Skybox` and GPU-filtered IBL.
fn build_sky_cubemap(sky: &str) -> Image {
    const SIZE: u32 = 64;
    let (zenith, horizon, ground, sun_dir, sun_col, sun_glow, stars) = match sky {
        "flat" => (
            [0.055f32, 0.082, 0.150],
            [0.095, 0.135, 0.225],
            [0.040, 0.058, 0.105],
            Vec3::new(0.22, 0.42, 0.88).normalize(),
            [0.95, 0.96, 1.0],
            0.0f32,
            false,
        ),
        "sunset" => (
            [0.10, 0.14, 0.36],
            [0.98, 0.44, 0.24],
            [0.14, 0.10, 0.12],
            Vec3::new(0.60, 0.34, 0.72).normalize(),
            [1.0, 0.72, 0.40],
            1.4,
            false,
        ),
        "night" => (
            [0.010, 0.016, 0.045],
            [0.085, 0.055, 0.165],
            [0.015, 0.018, 0.036],
            Vec3::new(-0.38, 0.78, 0.49).normalize(),
            [0.45, 0.62, 1.0],
            0.4,
            true,
        ),
        "studio" => (
            [0.18, 0.22, 0.28],
            [0.36, 0.40, 0.46],
            [0.15, 0.17, 0.20],
            Vec3::new(0.45, 0.82, 0.35).normalize(),
            [1.0, 0.98, 0.95],
            0.35,
            false,
        ),
        _ => (
            // "day"
            [0.16, 0.44, 0.90],
            [0.68, 0.84, 0.98],
            [0.22, 0.28, 0.30],
            Vec3::new(0.50, 0.78, 0.38).normalize(),
            [1.0, 0.95, 0.86],
            0.95,
            false,
        ),
    };

    let mut data = Vec::with_capacity((SIZE * SIZE * 6 * 4) as usize);
    let inv = 2.0 / SIZE as f32;
    for face in 0..6 {
        for y in 0..SIZE {
            let v = (y as f32 + 0.5) * inv - 1.0;
            for x in 0..SIZE {
                let u = (x as f32 + 0.5) * inv - 1.0;
                let dir = match face {
                    0 => Vec3::new(1.0, -v, -u),  // +X
                    1 => Vec3::new(-1.0, -v, u),  // -X
                    2 => Vec3::new(u, 1.0, v),    // +Y
                    3 => Vec3::new(u, -1.0, -v),  // -Y
                    4 => Vec3::new(u, -v, 1.0),   // +Z
                    _ => Vec3::new(-u, -v, -1.0), // -Z
                }
                .normalize();

                let mut col = if dir.y >= 0.0 {
                    let t = dir.y.powf(0.52);
                    [
                        horizon[0] + (zenith[0] - horizon[0]) * t,
                        horizon[1] + (zenith[1] - horizon[1]) * t,
                        horizon[2] + (zenith[2] - horizon[2]) * t,
                    ]
                } else {
                    let t = (-dir.y).powf(0.45);
                    [
                        horizon[0] + (ground[0] - horizon[0]) * t,
                        horizon[1] + (ground[1] - horizon[1]) * t,
                        horizon[2] + (ground[2] - horizon[2]) * t,
                    ]
                };

                let sun_align = dir.dot(sun_dir).max(0.0);
                if sun_align > 0.65 && sun_glow > 0.0 {
                    let halo = sun_align.powf(16.0) * 0.28 * sun_glow;
                    let disc = sun_align.powf(320.0) * 1.4 * sun_glow;
                    for ch in 0..3 {
                        col[ch] += sun_col[ch] * (halo + disc);
                    }
                }

                if stars && dir.y > 0.06 {
                    let sx = (dir.x * 160.0).floor() as i32;
                    let sy = (dir.y * 160.0).floor() as i32;
                    let sz = (dir.z * 160.0).floor() as i32;
                    let h = hash2(sx.wrapping_mul(31).wrapping_add(sz), sy.wrapping_mul(17));
                    if h > 0.992 {
                        let b = ((h - 0.992) / 0.008) * dir.y.min(0.75) * 1.2;
                        col[0] += b * 0.85;
                        col[1] += b * 0.92;
                        col[2] += b * 1.0;
                    }
                }

                // Gamma-encode linear sky values into Rgba8UnormSrgb
                let to_srgb = |c: f32| -> u8 {
                    (c.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8
                };
                data.push(to_srgb(col[0]));
                data.push(to_srgb(col[1]));
                data.push(to_srgb(col[2]));
                data.push(255);
            }
        }
    }

    let mut img = Image::new(
        Extent3d {
            width: SIZE,
            height: SIZE,
            depth_or_array_layers: 6,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
    img
}

fn apply_sky_cubemap_to_camera(
    sky: &str,
    cam_ent: Option<Entity>,
    commands: &mut Commands,
    images: &mut Assets<Image>,
) {
    let Some(cam) = cam_ent else {
        return;
    };
    let cubemap_h = images.add(build_sky_cubemap(sky));
    let (skybox_brightness, ibl_intensity) = match sky {
        "flat" => (0.0, 320.0),
        "night" => (750.0, 420.0),
        "sunset" => (1_150.0, 720.0),
        "studio" => (950.0, 680.0),
        _ => (1_350.0, 820.0),
    };
    let mut ec = commands.entity(cam);
    // Remove previous prefiltered IBL so Bevy regenerates it for the new sky cubemap
    ec.remove::<EnvironmentMapLight>();
    if sky == "flat" {
        ec.remove::<Skybox>();
    } else {
        ec.insert(Skybox {
            image: Some(cubemap_h.clone()),
            brightness: skybox_brightness,
            rotation: Quat::IDENTITY,
        });
    }
    ec.insert(GeneratedEnvironmentMapLight {
        environment_map: cubemap_h,
        intensity: ibl_intensity,
        rotation: Quat::IDENTITY,
        affects_lightmapped_mesh_diffuse: true,
    });
}

fn spawn_ambient_weather(
    sky: &str,
    weather: &str,
    commands: &mut Commands,
    registry: &mut AssetRegistry,
    materials: &mut Assets<StandardMaterial>,
) {
    let eff = if weather.is_empty() || weather == "auto" {
        match sky {
            "night" => "rain",
            "sunset" => "ash",
            "flat" | "studio" => "none",
            _ => "dust",
        }
    } else {
        weather
    };
    if eff == "none" {
        return;
    }
    let Some(mesh_h) = registry.weather_mesh.clone() else {
        return;
    };
    let (count, color, em, scale, base_vel, is_rain) = match eff {
        "rain" => (
            64usize,
            Color::srgba(0.55, 0.82, 1.0, 0.58),
            LinearRgba::rgb(0.35, 0.72, 1.25),
            Vec3::new(0.65, 1.85, 0.65),
            Vec3::new(-1.1, -15.5, -0.4),
            true,
        ),
        "snow" => (
            56usize,
            Color::srgba(0.95, 0.98, 1.0, 0.85),
            LinearRgba::rgb(0.85, 0.90, 1.0),
            Vec3::new(1.8, 0.16, 1.8),
            Vec3::new(0.45, -2.2, 0.25),
            false,
        ),
        "fireflies" => (
            44usize,
            Color::srgba(0.88, 1.0, 0.35, 0.90),
            LinearRgba::rgb(2.2, 2.8, 0.45),
            Vec3::new(1.6, 0.15, 1.6),
            Vec3::new(0.30, 0.45, 0.25),
            false,
        ),
        "ash" => (
            44usize,
            Color::srgba(1.0, 0.62, 0.25, 0.78),
            LinearRgba::rgb(2.2, 0.85, 0.22),
            Vec3::new(1.5, 0.22, 1.5),
            Vec3::new(0.6, 1.4, 0.4),
            false,
        ),
        _ => (
            // sunlit drifting dust motes
            32usize,
            Color::srgba(1.0, 0.97, 0.82, 0.42),
            LinearRgba::rgb(0.85, 0.80, 0.55),
            Vec3::new(1.2, 0.16, 1.2),
            Vec3::new(0.35, 0.25, 0.20),
            false,
        ),
    };
    let mat_h = materials.add(StandardMaterial {
        base_color: color,
        emissive: em,
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        ..default()
    });
    for i in 0..count {
        let rx = (hash2(i as i32, 11) - 0.5) * 30.0;
        let ry = (hash2(i as i32, 23) - 0.35) * 16.0;
        let rz = (hash2(i as i32, 37) - 0.5) * 30.0;
        let phase = hash2(i as i32, 51) * std::f32::consts::TAU;
        let ent = commands
            .spawn((
                Mesh3d(mesh_h.clone()),
                MeshMaterial3d(mat_h.clone()),
                Transform::from_xyz(rx, ry, rz).with_scale(scale),
                AmbientWeatherParticle {
                    vel: base_vel * (0.8 + 0.4 * hash2(i as i32, 71)),
                    offset: Vec3::new(rx, ry, rz),
                    phase,
                    is_rain,
                },
            ))
            .id();
        registry.weather_entities.push(ent);
    }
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
            ambient.brightness = 240.0;
            sun.color = Color::srgb(1.0, 0.86, 0.68);
            sun.illuminance = 13_500.0;
            fog.color = Color::srgba(0.84, 0.52, 0.36, 1.0);
            fog.falloff = FogFalloff::from_visibility(160.0);
        }
        "night" => {
            clear_color.0 = Color::srgb(0.025, 0.038, 0.088);
            ambient.color = Color::srgb(0.42, 0.56, 0.92);
            ambient.brightness = 140.0;
            sun.color = Color::srgb(0.55, 0.72, 1.0);
            sun.illuminance = 3_200.0;
            fog.color = Color::srgba(0.03, 0.045, 0.11, 1.0);
            fog.falloff = FogFalloff::from_visibility(140.0);
        }
        "studio" => {
            clear_color.0 = Color::srgb(0.24, 0.27, 0.33);
            ambient.color = Color::srgb(0.92, 0.95, 1.0);
            ambient.brightness = 320.0;
            sun.color = Color::srgb(1.0, 0.98, 0.96);
            sun.illuminance = 10_000.0;
            fog.color = Color::srgba(0.24, 0.27, 0.33, 1.0);
            fog.falloff = FogFalloff::from_visibility(220.0);
        }
        _ => {
            clear_color.0 = Color::srgb(0.46, 0.73, 0.95);
            ambient.color = Color::srgb(0.84, 0.92, 1.0);
            ambient.brightness = 260.0;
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
    for d_ent in registry.dynamic_lights.drain(..) {
        commands.entity(d_ent).despawn();
    }
    for v_ent in registry.vfx_entities.drain(..) {
        commands.entity(v_ent).despawn();
    }
    for w_ent in registry.weather_entities.drain(..) {
        commands.entity(w_ent).despawn();
    }
    for ft_ent in registry.floating_text_entities.drain(..) {
        commands.entity(ft_ent).despawn();
    }
    for (_, (frame_ent, _)) in registry.healthbar_entities.drain() {
        commands.entity(frame_ent).despawn();
    }
    registry.latest_healthbars.clear();
    registry.spawned_rig_limbs.clear();
    if let Some(cam) = registry.cam_ent {
        commands
            .entity(cam)
            .remove::<Skybox>()
            .remove::<GeneratedEnvironmentMapLight>()
            .remove::<EnvironmentMapLight>();
    }
    registry.part_meshes.clear();
    registry.rig_limbs.clear();
    registry.rig_has_weapon.clear();
    registry.prefab_anims.clear();
    registry.prefab_trails.clear();
    registry.last_trail_pos.clear();
    registry.emissive_parts.clear();
    registry.living_materials.clear();
    registry.active_sky.clear();
    registry.active_weather.clear();
    registry.player_mesh = None;
    sim.session = None;
    sim.is_fps = false;
    sim.player_mode = None;
    sim.show_crosshair = false;
    sim.viewmodel_recoil = 0.0;
    sim.viewmodel_bob = 0.0;
    sim.cam_initialized = false;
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
    apply_sky_cubemap_to_camera(&game.world.sky, registry.cam_ent, commands, images);
    registry.active_sky = game.world.sky.clone();
    registry.active_weather = game.world.weather.clone();

    // Upload embedded PNG textures (sprites & surface decals)
    let game_textures: Vec<Handle<Image>> = game
        .textures
        .iter()
        .map(|tex| {
            let mut img = Image::new(
                Extent3d {
                    width: tex.width,
                    height: tex.height,
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                tex.rgba.clone(),
                TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::default(),
            );
            img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                ..default()
            });
            images.add(img)
        })
        .collect();

    for pf in &game.prefabs {
        if pf.anim != VisualAnim::None {
            registry.prefab_anims.insert(pf.id, pf.anim);
        }
        if let Some(col) = pf.trail_color {
            registry.prefab_trails.insert(pf.id, col);
        }
    }

    for (name, gm) in &game.parts {
        let subs = build_part_submeshes(
            gm,
            meshes,
            materials,
            images,
            &game_textures,
            &mut registry.living_materials,
        );
        registry.part_meshes.insert(name.clone(), subs);

        // Track compact bright emissive parts so we can automatically attach real dynamic point lights
        let bb = gm.aabb();
        let he = bb.half_extents();
        let max_dim = he[0].max(he[1]).max(he[2]);
        if max_dim <= 4.5 {
            if let Some(em_mat) = gm.material_palette().iter().find(|m| m.emissive >= 0.7) {
                let c = bb.center();
                registry.emissive_parts.insert(
                    name.clone(),
                    (em_mat.color, em_mat.emissive, Vec3::new(c[0], c[1], c[2])),
                );
            }
        }
    }

    // Pool of up to 8 dynamic point lights that follow active compact emissive entities
    for _ in 0..8 {
        let ent = commands
            .spawn((
                PointLight {
                    intensity: 0.0,
                    range: 14.0,
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::from_xyz(0.0, -500.0, 0.0),
            ))
            .id();
        registry.dynamic_lights.push(ent);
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

    for (rname, rig) in &game.rigs {
        let mut built = Vec::with_capacity(rig.limbs.len());
        for limb in &rig.limbs {
            let subs = build_part_submeshes(
                &limb.mesh,
                meshes,
                materials,
                images,
                &game_textures,
                &mut registry.living_materials,
            );
            built.push((limb.kind, Vec3::from_array(limb.pivot), subs));
        }
        let has_weapon =
            !rig.config.weapon.eq_ignore_ascii_case("none") && !rig.config.weapon.is_empty();
        registry.rig_limbs.insert(rname.clone(), built);
        registry.rig_has_weapon.insert(rname.clone(), has_weapon);
    }

    if let Some(pl) = &game.player {
        sim.is_fps = matches!(pl.mode, PlayerMode::Fps);
        sim.player_mode = Some(pl.mode.clone());
        sim.show_crosshair = pl.crosshair;
        let mut pm = GeomMesh::make_cylinder(pl.radius, pl.height, 16);
        pm.apply_material(Material {
            color: [0.18, 0.82, 0.78],
            roughness: 0.45,
            clearcoat: 0.25,
            ..Default::default()
        });
        registry.player_mesh = Some(build_part_submeshes(
            &pm,
            meshes,
            materials,
            images,
            &game_textures,
            &mut registry.living_materials,
        ));
    }

    spawn_ambient_weather(&game.world.sky, &game.world.weather, commands, registry, materials);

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

                                        if let Some(best) = launcher.high_scores.best_score(&entry.path) {
                                            tags.spawn((
                                                Node {
                                                    padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                                                    border_radius: BorderRadius::all(Val::Px(99.0)),
                                                    border: UiRect::all(Val::Px(1.0)),
                                                    ..default()
                                                },
                                                BackgroundColor(Color::srgba(0.28, 0.20, 0.04, 0.90)),
                                                BorderColor::all(Color::srgba(0.98, 0.78, 0.20, 0.75)),
                                                Pickable::IGNORE,
                                            ))
                                            .with_children(|p| {
                                                p.spawn((
                                                    Text::new(format!("BEST {}", best)),
                                                    TextFont {
                                                        font_size: FontSize::Px(12.0),
                                                        ..default()
                                                    },
                                                    TextColor(Color::srgb(1.0, 0.86, 0.35)),
                                                    Pickable::IGNORE,
                                                ));
                                            });
                                        }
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
                                            if let Some(best) =
                                                launcher.high_scores.best_score(&entry.path)
                                            {
                                                cov.spawn((
                                                    Node {
                                                        position_type: PositionType::Absolute,
                                                        left: Val::Px(6.0),
                                                        top: Val::Px(6.0),
                                                        padding: UiRect::axes(
                                                            Val::Px(7.0),
                                                            Val::Px(2.0),
                                                        ),
                                                        border_radius: BorderRadius::all(Val::Px(
                                                            6.0,
                                                        )),
                                                        ..default()
                                                    },
                                                    BackgroundColor(Color::srgba(
                                                        0.28, 0.20, 0.04, 0.88,
                                                    )),
                                                    Pickable::IGNORE,
                                                ))
                                                .with_children(|badge| {
                                                    badge.spawn((
                                                        Text::new(format!("BEST {}", best)),
                                                        TextFont {
                                                            font_size: FontSize::Px(10.0),
                                                            ..default()
                                                        },
                                                        TextColor(Color::srgb(1.0, 0.86, 0.35)),
                                                        Pickable::IGNORE,
                                                    ));
                                                });
                                            }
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

            // Crisp Dynamic Tactical Crosshair (Pickable::IGNORE so it never blocks clicks)
            if sim.show_crosshair && !launcher.paused {
                let arm_col = Color::srgba(0.28, 0.98, 0.72, 0.88);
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
                        Node {
                            width: Val::Px(26.0),
                            height: Val::Px(26.0),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .with_children(|ret| {
                        // Center dot
                        ret.spawn((
                            Node {
                                width: Val::Px(2.0),
                                height: Val::Px(2.0),
                                border_radius: BorderRadius::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.95)),
                            Pickable::IGNORE,
                        ));
                        // Top tick
                        ret.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                top: Val::Px(0.0),
                                width: Val::Px(2.0),
                                height: Val::Px(8.0),
                                ..default()
                            },
                            BackgroundColor(arm_col),
                            Pickable::IGNORE,
                        ));
                        // Bottom tick
                        ret.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                bottom: Val::Px(0.0),
                                width: Val::Px(2.0),
                                height: Val::Px(8.0),
                                ..default()
                            },
                            BackgroundColor(arm_col),
                            Pickable::IGNORE,
                        ));
                        // Left tick
                        ret.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(0.0),
                                width: Val::Px(8.0),
                                height: Val::Px(2.0),
                                ..default()
                            },
                            BackgroundColor(arm_col),
                            Pickable::IGNORE,
                        ));
                        // Right tick
                        ret.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                right: Val::Px(0.0),
                                width: Val::Px(8.0),
                                height: Val::Px(2.0),
                                ..default()
                            },
                            BackgroundColor(arm_col),
                            Pickable::IGNORE,
                        ));
                    });
                });
            }

            // Runtime Toast Notification Pill (`toast(msg, duration)`)
            root.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(64.0),
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::Center,
                    display: Display::None,
                    ..default()
                },
                Pickable::IGNORE,
                ZIndex(30),
                ToastBoxUi,
            ))
            .with_children(|wrap| {
                wrap.spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(20.0), Val::Px(9.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(99.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.04, 0.08, 0.16, 0.90)),
                    BorderColor::all(Color::srgba(0.24, 0.84, 0.98, 0.85)),
                    Pickable::IGNORE,
                ))
                .with_children(|pill| {
                    pill.spawn((
                        Text::new(""),
                        TextFont {
                            font_size: FontSize::Px(15.0),
                            ..default()
                        },
                        TextColor(TEXT_PRIMARY),
                        Pickable::IGNORE,
                        ToastBodyText,
                    ));
                });
            });

            // Runtime Cinematic Dialogue Box (`dialogue(speaker, text, duration)`)
            root.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    bottom: Val::Px(54.0),
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::Center,
                    display: Display::None,
                    ..default()
                },
                Pickable::IGNORE,
                ZIndex(30),
                DialogueBoxUi,
            ))
            .with_children(|wrap| {
                wrap.spawn((
                    Node {
                        min_width: Val::Px(460.0),
                        max_width: Val::Px(740.0),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(6.0),
                        padding: UiRect::axes(Val::Px(22.0), Val::Px(14.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(12.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.04, 0.06, 0.12, 0.92)),
                    BorderColor::all(Color::srgba(0.26, 0.82, 0.98, 0.85)),
                    Pickable::IGNORE,
                ))
                .with_children(|box_node| {
                    box_node.spawn((
                        Text::new(""),
                        TextFont {
                            font_size: FontSize::Px(13.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.32, 0.92, 1.0)),
                        Pickable::IGNORE,
                        DialogueSpeakerText,
                    ));
                    box_node.spawn((
                        Text::new(""),
                        TextFont {
                            font_size: FontSize::Px(16.0),
                            ..default()
                        },
                        TextColor(TEXT_PRIMARY),
                        Pickable::IGNORE,
                        DialogueBodyText,
                    ));
                });
            });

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
                            Text::new("WASD Move  •  Space Jump  •  Click Fire  •  Right-Drag Aim/Orbit  •  C Camera  •  M Mute  •  ESC Menu"),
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
    mut audio: ResMut<AudioResource>,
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
            &mut audio,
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
    mut audio: ResMut<AudioResource>,
    sim: Res<SimState>,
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
                if keys.just_pressed(KeyCode::KeyM) {
                    audio.0.muted = !audio.0.muted;
                    if audio.0.muted {
                        audio.0.stop_music();
                    }
                    launcher.toast = Some(if audio.0.muted {
                        "Audio muted (press M to unmute)".to_string()
                    } else {
                        "Audio enabled".to_string()
                    });
                    launcher.ui_dirty = true;
                }
                if keys.just_pressed(KeyCode::F12) {
                    if let Some(session) = sim.session.as_ref() {
                        let snap = session.snapshot();
                        let game = session.game();
                        let named_idx = sim.camera_idx.saturating_sub(1);
                        let cam_cfg = game
                            .cameras
                            .get(named_idx)
                            .cloned()
                            .unwrap_or_else(|| vsdbox_render::resolve_camera(game, None));
                        let slug: String = sim
                            .game_title
                            .chars()
                            .map(|c| {
                                if c.is_ascii_alphanumeric() {
                                    c.to_ascii_lowercase()
                                } else {
                                    '_'
                                }
                            })
                            .collect();
                        let out_path = GameLibrary::default_root_dir()
                            .join("screenshots")
                            .join(format!("{}_t{}.png", slug.trim_matches('_'), snap.tick));
                        match vsdbox_render::render_snapshot_to_png(
                            game,
                            &snap,
                            &cam_cfg,
                            vsdbox_render::RenderOptions {
                                width: 1280,
                                height: 720,
                                show_hud: true,
                            },
                            &out_path,
                        ) {
                            Ok(()) => {
                                audio.0.play("click", 1.2, 0.7);
                                launcher.toast = Some(format!("Screenshot saved: {}", out_path.display()));
                            }
                            Err(e) => {
                                launcher.toast = Some(format!("Screenshot failed: {}", e));
                            }
                        }
                        launcher.ui_dirty = true;
                    }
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
    audio: &mut AudioResource,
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
                audio.0.stop_music();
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
                    audio.0.stop_music();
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
                audio.0.stop_music();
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
            sim.cam_initialized = false;
            launcher.paused = false;
            launcher.ui_dirty = true;
        }
        UiAction::BackToLibrary => {
            audio.0.stop_music();
            clear_active_scene(commands, sim, registry, clear_color);
            launcher.screen = AppScreen::Library;
            launcher.paused = false;
            launcher.ui_dirty = true;
        }
        UiAction::QuitApp => {
            audio.0.stop_music();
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
    if sim.is_fps {
        if keys.pressed(KeyCode::ArrowLeft) {
            sim.yaw += 0.04;
        }
        if keys.pressed(KeyCode::ArrowRight) {
            sim.yaw -= 0.04;
        }
    }
    // Hold right mouse button for smooth 360-degree FPS aiming or TPS orbital camera look
    let allow_mouse_orbit = matches!(
        sim.player_mode,
        Some(PlayerMode::Fps | PlayerMode::Tps) | None
    );
    if allow_mouse_orbit && mouse.pressed(MouseButton::Right) && motion.delta != Vec2::ZERO {
        sim.yaw -= motion.delta.x * 0.0045;
        let (pmin, pmax) = if sim.is_fps { (-0.85, 0.85) } else { (-0.55, 0.45) };
        sim.pitch = (sim.pitch - motion.delta.y * 0.0035).clamp(pmin, pmax);
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct SkySyncParams<'w, 's> {
    images: ResMut<'w, Assets<Image>>,
    clear_color: ResMut<'w, ClearColor>,
    ambient: ResMut<'w, GlobalAmbientLight>,
    fog_q: Query<'w, 's, &'static mut DistanceFog, With<MainCamera>>,
    sun_q: Query<'w, 's, &'static mut DirectionalLight, With<SunLight>>,
}

#[allow(clippy::too_many_arguments)]
fn step_simulation_and_sync(
    mut launcher: ResMut<LauncherState>,
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut sky_sync: SkySyncParams,
    mut shake: ResMut<CameraShakeState>,
    mut hitstop: ResMut<HitstopState>,
    mut audio: ResMut<AudioResource>,
    mut visuals: Query<(&mut Transform, &mut Visibility), (With<SimVisualEntity>, Without<PointLight>)>,
    mut dyn_lights: Query<(&mut Transform, &mut PointLight), Without<SimVisualEntity>>,
) {
    if launcher.screen != AppScreen::Playing || launcher.paused {
        return;
    }
    if hitstop.time_left > 0.0 {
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

    // Drive FPS weapon viewmodel kick & stride bob
    if frame.fire {
        sim.viewmodel_recoil = (sim.viewmodel_recoil + 0.55).min(1.0);
    } else {
        sim.viewmodel_recoil = (sim.viewmodel_recoil * 0.78).max(0.0);
    }
    let move_mag = (frame.move_x * frame.move_x + frame.move_z * frame.move_z).sqrt();
    if move_mag > 0.1 {
        sim.viewmodel_bob += 0.16;
    }

    let (snap, tick_hz, vfx_events, shake_events, floating_texts, hitstop_ms, sfx_events, music_ev) = {
        let Some(session) = sim.session.as_mut() else {
            return;
        };
        if let Err(err) = session.step(&frame) {
            sim.status_error = Some(format!("Game paused: {}", err.details));
            return;
        }
        let tick_hz = session.game().world.tick_hz.max(1) as f32;
        let snap = session.snapshot();
        let (vfxs, shakes, texts, hs_ms, sfxs) = session.drain_fx_events();
        let music_ev = session.drain_music_event();
        (snap, tick_hz, vfxs, shakes, texts, hs_ms, sfxs, music_ev)
    };

    // Trigger procedural SFX & looping music playback
    for sfx in sfx_events {
        audio.0.play(&sfx.kind, sfx.pitch, sfx.volume);
    }
    if let Some(m) = music_ev {
        audio.0.play_music(&m.track, m.volume);
    }

    // Record persistent local high score whenever HUD "score" beats previous best
    if let Some(ref active_path) = launcher.active_file.clone() {
        if let Some(val) = snap.hud.get("score") {
            let sc = shared_hud::telemetry_as_f32(val).round() as i32;
            if sc > 0 {
                launcher.high_scores.record_score(active_path, sc);
            }
        }
    }

    // Apply live runtime `set_sky(...)` or `set_weather(...)` changes smoothly
    if snap.sky != registry.active_sky || snap.weather != registry.active_weather {
        if snap.sky != registry.active_sky {
            let mut fallback_fog = DistanceFog::default();
            let mut fallback_sun = DirectionalLight::default();
            let mut fog = sky_sync.fog_q.single_mut().ok();
            let mut sun = sky_sync.sun_q.single_mut().ok();
            apply_sky_atmosphere(
                &snap.sky,
                &mut sky_sync.clear_color,
                &mut sky_sync.ambient,
                fog.as_deref_mut().unwrap_or(&mut fallback_fog),
                sun.as_deref_mut().unwrap_or(&mut fallback_sun),
            );
            apply_sky_cubemap_to_camera(
                &snap.sky,
                registry.cam_ent,
                &mut commands,
                &mut sky_sync.images,
            );
            registry.active_sky = snap.sky.clone();
        }
        for w_ent in registry.weather_entities.drain(..) {
            commands.entity(w_ent).despawn();
        }
        registry.active_weather = snap.weather.clone();
        spawn_ambient_weather(
            &registry.active_sky.clone(),
            &registry.active_weather.clone(),
            &mut commands,
            &mut registry,
            &mut materials,
        );
    }

    // Apply brief impact hitstop freeze frame
    if hitstop_ms > 0.0 {
        hitstop.time_left = hitstop.time_left.max((hitstop_ms / 1000.0).clamp(0.01, 0.25));
    }

    // Spawn world-projected floating combat / score text popups
    for ft in floating_texts {
        let ent = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-400.0),
                    top: Val::Px(-400.0),
                    padding: UiRect::axes(Val::Px(7.0), Val::Px(3.0)),
                    border_radius: BorderRadius::all(Val::Px(5.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.04, 0.06, 0.12, 0.78)),
                ZIndex(45),
                FloatingTextPopup {
                    world_pos: Vec3::from_array(ft.position),
                    age: 0.0,
                    max_age: 1.15,
                },
            ))
            .with_children(|cb| {
                cb.spawn((
                    Text::new(ft.text),
                    TextFont {
                        font_size: FontSize::Px(16.0),
                        ..default()
                    },
                    TextColor(Color::srgb(ft.color[0], ft.color[1], ft.color[2])),
                ));
            })
            .id();
        registry.floating_text_entities.push(ent);
    }

    // Apply camera shake requests
    if let Some(sh) = shake_events {
        shake.intensity = shake.intensity.max(sh.intensity.clamp(0.0, 2.5));
        let dur = sh.duration.clamp(0.05, 2.0);
        if dur > shake.time_left {
            shake.time_left = dur;
            shake.total_dur = dur;
        }
    }

    // Spawn real-time 3D/2D glowing VFX particles, shockwave rings, and explosion flash lights
    if !vfx_events.is_empty() {
        let sphere_h = registry.vfx_sphere.clone();
        let ring_h = registry.vfx_ring.clone();
        let seed_tick = snap.tick as i32;
        for (ei, ev) in vfx_events.iter().enumerate() {
            let origin = Vec3::from_array(ev.position);
            let sc = ev.scale.clamp(0.25, 4.0);
            let col = Color::srgb(ev.color[0], ev.color[1], ev.color[2]);
            let em_gain = if ev.kind == "smoke" || ev.kind == "dust" {
                0.25
            } else {
                4.2
            };
            let mat_h = materials.add(StandardMaterial {
                base_color: if ev.kind == "smoke" || ev.kind == "dust" {
                    Color::srgba(ev.color[0], ev.color[1], ev.color[2], 0.65)
                } else {
                    col
                },
                emissive: LinearRgba::rgb(
                    ev.color[0] * em_gain,
                    ev.color[1] * em_gain,
                    ev.color[2] * em_gain,
                ),
                unlit: true,
                alpha_mode: if ev.kind == "smoke" || ev.kind == "dust" {
                    AlphaMode::Blend
                } else {
                    AlphaMode::Opaque
                },
                ..default()
            });

            match ev.kind.as_str() {
                "ring" => {
                    if let Some(ref rh) = ring_h {
                        let ent = commands
                            .spawn((
                                Mesh3d(rh.clone()),
                                MeshMaterial3d(mat_h),
                                Transform::from_translation(origin + Vec3::Y * 0.15)
                                    .with_scale(Vec3::splat(0.35 * sc)),
                                VfxParticle {
                                    vel: Vec3::ZERO,
                                    gravity: 0.0,
                                    age: 0.0,
                                    max_age: 0.42,
                                    start_scale: 0.35 * sc,
                                    end_scale: 3.1 * sc,
                                    is_ring: true,
                                },
                            ))
                            .id();
                        registry.vfx_entities.push(ent);
                    }
                }
                "smoke" | "dust" => {
                    if let Some(ref sh) = sphere_h {
                        for pi in 0..6 {
                            let k = seed_tick.wrapping_mul(31) + ei as i32 * 19 + pi;
                            let vx = (hash2(k, 1) - 0.5) * 3.0 * sc;
                            let vy = (0.8 + hash2(k, 2) * 2.4) * sc;
                            let vz = (hash2(k, 3) - 0.5) * 3.0 * sc;
                            let ent = commands
                                .spawn((
                                    Mesh3d(sh.clone()),
                                    MeshMaterial3d(mat_h.clone()),
                                    Transform::from_translation(origin)
                                        .with_scale(Vec3::splat(0.35 * sc)),
                                    VfxParticle {
                                        vel: Vec3::new(vx, vy, vz),
                                        gravity: -0.6,
                                        age: 0.0,
                                        max_age: 0.65 + hash2(k, 4) * 0.25,
                                        start_scale: 0.35 * sc,
                                        end_scale: 1.55 * sc,
                                        is_ring: false,
                                    },
                                ))
                                .id();
                            registry.vfx_entities.push(ent);
                        }
                    }
                }
                "explosion" => {
                    if let Some(ref sh) = sphere_h {
                        for pi in 0..14 {
                            let k = seed_tick.wrapping_mul(47) + ei as i32 * 29 + pi;
                            let vx = (hash2(k, 11) - 0.5) * 11.0 * sc;
                            let vy = (2.2 + hash2(k, 12) * 8.5) * sc;
                            let vz = (hash2(k, 13) - 0.5) * 11.0 * sc;
                            let ent = commands
                                .spawn((
                                    Mesh3d(sh.clone()),
                                    MeshMaterial3d(mat_h.clone()),
                                    Transform::from_translation(origin)
                                        .with_scale(Vec3::splat(0.45 * sc)),
                                    VfxParticle {
                                        vel: Vec3::new(vx, vy, vz),
                                        gravity: 13.5,
                                        age: 0.0,
                                        max_age: 0.42 + hash2(k, 14) * 0.28,
                                        start_scale: 0.48 * sc,
                                        end_scale: 0.02,
                                        is_ring: false,
                                    },
                                ))
                                .id();
                            registry.vfx_entities.push(ent);
                        }
                    }
                    let flash_ent = commands
                        .spawn((
                            PointLight {
                                color: col,
                                intensity: 95_000.0 * sc,
                                range: (12.0 + sc * 8.0).clamp(10.0, 32.0),
                                shadow_maps_enabled: false,
                                ..default()
                            },
                            Transform::from_translation(origin + Vec3::Y * 0.4),
                            VfxFlashLight {
                                age: 0.0,
                                max_age: 0.38,
                                peak_intensity: 95_000.0 * sc,
                            },
                        ))
                        .id();
                    registry.vfx_entities.push(flash_ent);
                }
                _ => {
                    // "sparks" | "hit"
                    if let Some(ref sh) = sphere_h {
                        for pi in 0..8 {
                            let k = seed_tick.wrapping_mul(53) + ei as i32 * 17 + pi;
                            let vx = (hash2(k, 21) - 0.5) * 8.5 * sc;
                            let vy = (1.5 + hash2(k, 22) * 5.5) * sc;
                            let vz = (hash2(k, 23) - 0.5) * 8.5 * sc;
                            let ent = commands
                                .spawn((
                                    Mesh3d(sh.clone()),
                                    MeshMaterial3d(mat_h.clone()),
                                    Transform::from_translation(origin)
                                        .with_scale(Vec3::splat(0.22 * sc)),
                                    VfxParticle {
                                        vel: Vec3::new(vx, vy, vz),
                                        gravity: 11.0,
                                        age: 0.0,
                                        max_age: 0.28 + hash2(k, 24) * 0.16,
                                        start_scale: 0.22 * sc,
                                        end_scale: 0.01,
                                        is_ring: false,
                                    },
                                ))
                                .id();
                            registry.vfx_entities.push(ent);
                        }
                    }
                    let flash_ent = commands
                        .spawn((
                            PointLight {
                                color: col,
                                intensity: 36_000.0 * sc,
                                range: 10.0,
                                shadow_maps_enabled: false,
                                ..default()
                            },
                            Transform::from_translation(origin),
                            VfxFlashLight {
                                age: 0.0,
                                max_age: 0.22,
                                peak_intensity: 36_000.0 * sc,
                            },
                        ))
                        .id();
                    registry.vfx_entities.push(flash_ent);
                }
            }
        }
    }

    let hide_fps_player = sim.is_fps && sim.camera_idx == 0;
    let mut alive = HashSet::with_capacity(snap.entities.len());
    let mut dynamic_light_targets: Vec<(Vec3, [f32; 3], f32)> = Vec::with_capacity(8);
    let t_secs = snap.tick as f32 / tick_hz;
    let trail_sphere_h = registry.vfx_sphere.clone();

    for ent in &snap.entities {
        alive.insert(ent.entity_id);
        let base_pos = Vec3::from_array(ent.position);
        let base_rot = Quat::from_xyzw(
            ent.rotation[0],
            ent.rotation[1],
            ent.rotation[2],
            ent.rotation[3],
        );

        // Apply purely visual declarative prefab animation (`spin`, `bob`, `spin_bob`, `pulse`)
        let anim = ent
            .prefab_id
            .and_then(|pid| registry.prefab_anims.get(&pid).copied())
            .unwrap_or(VisualAnim::None);
        let (pos, rot, vis_scale) = match anim {
            VisualAnim::None => (base_pos, base_rot, Vec3::ONE),
            VisualAnim::Spin { deg_per_sec } => (
                base_pos,
                base_rot * Quat::from_rotation_y((deg_per_sec * t_secs).to_radians()),
                Vec3::ONE,
            ),
            VisualAnim::Bob { amp, hz } => {
                let dy = (t_secs * hz * std::f32::consts::TAU).sin() * amp;
                (base_pos + Vec3::Y * dy, base_rot, Vec3::ONE)
            }
            VisualAnim::SpinBob {
                deg_per_sec,
                amp,
                hz,
            } => {
                let dy = (t_secs * hz * std::f32::consts::TAU).sin() * amp;
                (
                    base_pos + Vec3::Y * dy,
                    base_rot * Quat::from_rotation_y((deg_per_sec * t_secs).to_radians()),
                    Vec3::ONE,
                )
            }
            VisualAnim::Pulse { amp, hz } => {
                let sc = (1.0 + (t_secs * hz * std::f32::consts::TAU).sin() * amp).max(0.25);
                (base_pos, base_rot, Vec3::splat(sc))
            }
        };

        // Emit glowing fading trail spheres behind moving entities with `trail: "#rrggbb"`
        if let Some(tcol) = ent
            .prefab_id
            .and_then(|pid| registry.prefab_trails.get(&pid).copied())
        {
            let should_emit = match registry.last_trail_pos.get(&ent.entity_id) {
                None => true,
                Some(&prev) => prev.distance_squared(pos) >= 0.04,
            };
            if should_emit {
                registry.last_trail_pos.insert(ent.entity_id, pos);
                if let Some(ref sh) = trail_sphere_h {
                    let mat_h = materials.add(StandardMaterial {
                        base_color: Color::srgba(tcol[0], tcol[1], tcol[2], 0.85),
                        emissive: LinearRgba::rgb(tcol[0] * 3.0, tcol[1] * 3.0, tcol[2] * 3.0),
                        unlit: true,
                        alpha_mode: AlphaMode::Blend,
                        ..default()
                    });
                    let tr_ent = commands
                        .spawn((
                            Mesh3d(sh.clone()),
                            MeshMaterial3d(mat_h),
                            Transform::from_translation(pos).with_scale(Vec3::splat(0.26)),
                            VfxParticle {
                                vel: Vec3::ZERO,
                                gravity: 0.0,
                                age: 0.0,
                                max_age: 0.34,
                                start_scale: 0.26,
                                end_scale: 0.02,
                                is_ring: false,
                            },
                        ))
                        .id();
                    registry.vfx_entities.push(tr_ent);
                }
            }
        }

        if dynamic_light_targets.len() < registry.dynamic_lights.len() {
            if let Some(ref pname) = ent.part_name {
                if let Some(&(col, em, local_c)) = registry.emissive_parts.get(pname) {
                    dynamic_light_targets.push((pos + rot * local_c, col, em));
                }
            }
        }

        let target_vis = if ent.is_player && hide_fps_player {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };

        if let Some(ref rname) = ent.rig_name {
            if let Some(rig_def) = registry.rig_limbs.get(rname).cloned() {
                let has_weapon = registry.rig_has_weapon.get(rname).copied().unwrap_or(false);
                let action = ent.active_anim.as_ref().map(|(k, a)| (k.as_str(), *a));
                let pose = vsdbox_geom::rig::eval_rig_pose(
                    ent.velocity,
                    ent.is_grounded,
                    t_secs,
                    has_weapon,
                    action,
                );
                let base_rot_faced = if let Some(yaw) = ent.facing_yaw {
                    Quat::from_rotation_y(yaw)
                } else {
                    rot
                };
                let root_pos = pos + Vec3::Y * pose.root_bob_y;
                let root_rot =
                    base_rot_faced * Quat::from_rotation_x(pose.root_lean_x_deg.to_radians());

                let limb_local_tf = |kind: vsdbox_geom::rig::LimbKind, pivot: Vec3| -> Transform {
                    let lp = match kind {
                        vsdbox_geom::rig::LimbKind::Torso => pose.torso,
                        vsdbox_geom::rig::LimbKind::Head => pose.head,
                        vsdbox_geom::rig::LimbKind::LeftArm => pose.left_arm,
                        vsdbox_geom::rig::LimbKind::RightArm => pose.right_arm,
                        vsdbox_geom::rig::LimbKind::LeftLeg => pose.left_leg,
                        vsdbox_geom::rig::LimbKind::RightLeg => pose.right_leg,
                    };
                    let t = Vec3::new(
                        pivot.x + lp.offset[0],
                        (pivot.y + lp.offset[1]) * pose.root_squash_y,
                        pivot.z + lp.offset[2],
                    );
                    let q = Quat::from_euler(
                        EulerRot::ZYX,
                        lp.rot_deg[2].to_radians(),
                        lp.rot_deg[1].to_radians(),
                        lp.rot_deg[0].to_radians(),
                    );
                    Transform::from_translation(t).with_rotation(q)
                };

                if let Some(&bevy_ent) = registry.spawned.get(&ent.entity_id) {
                    if let Ok((mut tf, mut vis)) = visuals.get_mut(bevy_ent) {
                        tf.translation = root_pos;
                        tf.rotation = root_rot;
                        tf.scale = vis_scale;
                        *vis = target_vis;
                    }
                    if let Some(limb_ents) = registry.spawned_rig_limbs.get(&ent.entity_id) {
                        for &(kind, pivot, lent) in limb_ents {
                            if let Ok((mut ltf, _)) = visuals.get_mut(lent) {
                                *ltf = limb_local_tf(kind, pivot);
                            }
                        }
                    }
                } else {
                    let mut limb_ents = Vec::with_capacity(rig_def.len());
                    let parent = commands
                        .spawn((
                            Transform::from_translation(root_pos)
                                .with_rotation(root_rot)
                                .with_scale(vis_scale),
                            target_vis,
                            SimVisualEntity,
                        ))
                        .with_children(|cb| {
                            for (kind, pivot, subs) in rig_def {
                                let lent = cb
                                    .spawn((
                                        limb_local_tf(kind, pivot),
                                        Visibility::Inherited,
                                        SimVisualEntity,
                                    ))
                                    .with_children(|lcb| {
                                        for (mesh_h, mat_h) in subs {
                                            lcb.spawn((Mesh3d(mesh_h), MeshMaterial3d(mat_h)));
                                        }
                                    })
                                    .id();
                                limb_ents.push((kind, pivot, lent));
                            }
                        })
                        .id();
                    registry.spawned.insert(ent.entity_id, parent);
                    registry.spawned_rig_limbs.insert(ent.entity_id, limb_ents);
                }
                continue;
            }
        }

        if let Some(&bevy_ent) = registry.spawned.get(&ent.entity_id) {
            if let Ok((mut tf, mut vis)) = visuals.get_mut(bevy_ent) {
                tf.translation = pos;
                tf.rotation = rot;
                tf.scale = vis_scale;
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
                            Transform::from_translation(pos)
                                .with_rotation(rot)
                                .with_scale(vis_scale),
                            target_vis,
                            SimVisualEntity,
                        ))
                        .id();
                    registry.spawned.insert(ent.entity_id, bevy_ent);
                } else if !subs.is_empty() {
                    let parent = commands
                        .spawn((
                            Transform::from_translation(pos)
                                .with_rotation(rot)
                                .with_scale(vis_scale),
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

    // Sync floating 3D healthbar UI entities with snapshot
    let mut alive_bars = HashSet::with_capacity(snap.healthbars.len());
    for hb in &snap.healthbars {
        alive_bars.insert(hb.entity_id);
        if !registry.healthbar_entities.contains_key(&hb.entity_id) {
            let mut fill_id = Entity::PLACEHOLDER;
            let frame_id = commands
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Px(68.0),
                        height: Val::Px(9.0),
                        padding: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(3.0)),
                        display: Display::None,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.86)),
                    ZIndex(18),
                    HealthbarFrameUi,
                ))
                .with_children(|cb| {
                    fill_id = cb
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Percent(100.0),
                                border_radius: BorderRadius::all(Val::Px(2.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgb(hb.color[0], hb.color[1], hb.color[2])),
                            HealthbarFillUi,
                        ))
                        .id();
                })
                .id();
            registry
                .healthbar_entities
                .insert(hb.entity_id, (frame_id, fill_id));
        }
    }
    let stale_bars: Vec<u32> = registry
        .healthbar_entities
        .keys()
        .copied()
        .filter(|id| !alive_bars.contains(id))
        .collect();
    for id in stale_bars {
        if let Some((frame_id, _)) = registry.healthbar_entities.remove(&id) {
            commands.entity(frame_id).despawn();
        }
    }
    registry.latest_healthbars = snap.healthbars.clone();

    // Position pooled dynamic emissive point lights
    for (idx, &light_ent) in registry.dynamic_lights.iter().enumerate() {
        if let Ok((mut tf, mut pl)) = dyn_lights.get_mut(light_ent) {
            if let Some(&(lpos, col, em)) = dynamic_light_targets.get(idx) {
                tf.translation = lpos;
                pl.color = Color::srgb(col[0], col[1], col[2]);
                pl.intensity = em * 22_000.0;
                pl.range = 14.0;
            } else {
                pl.intensity = 0.0;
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
        registry.spawned_rig_limbs.remove(&id);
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
    time: Res<Time>,
    mut sim: ResMut<SimState>,
    mut cam_q: Query<(&mut Transform, &mut Projection), With<MainCamera>>,
) {
    if launcher.screen != AppScreen::Playing {
        return;
    }
    let dt = time.delta_secs().min(0.05);
    let (yaw, pitch, camera_idx, initialized) = (
        sim.yaw,
        sim.pitch,
        sim.camera_idx,
        sim.cam_initialized,
    );
    let Some(session) = sim.session.as_ref() else {
        return;
    };
    let Ok((mut cam_tf, mut cam_proj)) = cam_q.single_mut() else {
        return;
    };
    let game: &CompiledGame = session.game();
    let snap = session.snapshot();

    if camera_idx == 0 {
        if let (Some(pl), Some((p_pos, p_rot))) = (&game.player, snap.player_pose) {
            let pos = Vec3::from_array(p_pos);
            let rot = Quat::from_xyzw(p_rot[0], p_rot[1], p_rot[2], p_rot[3]);
            match pl.mode {
                PlayerMode::Fps => {
                    set_camera_projection(&mut cam_proj, None, 65.0);
                    let eye = pos + Vec3::new(0.0, pl.height * 0.38, 0.0);
                    let look_rot = Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
                    *cam_tf = Transform::from_translation(eye).with_rotation(look_rot);
                    sim.cam_initialized = true;
                    return;
                }
                PlayerMode::Tps => {
                    set_camera_projection(&mut cam_proj, None, 55.0);
                    let dist = 6.5f32;
                    let horiz = dist * pitch.cos();
                    let orbit_offset = Vec3::new(
                        yaw.sin() * horiz,
                        (2.8 - pitch.sin() * dist * 0.72).clamp(1.1, 6.2),
                        yaw.cos() * horiz,
                    );
                    let target_tf = Transform::from_translation(pos + orbit_offset)
                        .looking_at(pos + Vec3::Y * 1.15, Vec3::Y);
                    if initialized {
                        let alpha = 1.0 - (-11.0 * dt).exp();
                        cam_tf.translation = cam_tf.translation.lerp(target_tf.translation, alpha);
                        cam_tf.rotation = cam_tf.rotation.slerp(target_tf.rotation, alpha);
                    } else {
                        *cam_tf = target_tf;
                    }
                    sim.cam_initialized = true;
                    return;
                }
                PlayerMode::Vehicle { .. } => {
                    set_camera_projection(&mut cam_proj, None, 55.0);
                    let back = rot * Vec3::new(0.0, 3.2, 8.5);
                    let target_tf = Transform::from_translation(pos + back)
                        .looking_at(pos + Vec3::Y * 0.8, Vec3::Y);
                    if initialized {
                        let alpha = 1.0 - (-9.0 * dt).exp();
                        cam_tf.translation = cam_tf.translation.lerp(target_tf.translation, alpha);
                        cam_tf.rotation = cam_tf.rotation.slerp(target_tf.rotation, alpha);
                    } else {
                        *cam_tf = target_tf;
                    }
                    sim.cam_initialized = true;
                    return;
                }
                PlayerMode::Side2D => {
                    let vh = game.cameras.first().and_then(|c| c.ortho).unwrap_or(12.0);
                    set_camera_projection(&mut cam_proj, Some(vh), 55.0);
                    let focus = Vec3::new(pos.x, pos.y + 1.2, 0.0);
                    let target_tf = Transform::from_xyz(focus.x, focus.y, 24.0)
                        .looking_at(focus, Vec3::Y);
                    if initialized {
                        let alpha = 1.0 - (-12.0 * dt).exp();
                        cam_tf.translation = cam_tf.translation.lerp(target_tf.translation, alpha);
                        cam_tf.rotation = target_tf.rotation;
                    } else {
                        *cam_tf = target_tf;
                    }
                    sim.cam_initialized = true;
                    return;
                }
                PlayerMode::TopDown2D => {
                    let vh = game.cameras.first().and_then(|c| c.ortho).unwrap_or(14.0);
                    set_camera_projection(&mut cam_proj, Some(vh), 55.0);
                    let focus = Vec3::new(pos.x, pos.y, 0.0);
                    let target_tf = Transform::from_xyz(focus.x, focus.y, 24.0)
                        .looking_at(focus, Vec3::Y);
                    if initialized {
                        let alpha = 1.0 - (-12.0 * dt).exp();
                        cam_tf.translation = cam_tf.translation.lerp(target_tf.translation, alpha);
                        cam_tf.rotation = target_tf.rotation;
                    } else {
                        *cam_tf = target_tf;
                    }
                    sim.cam_initialized = true;
                    return;
                }
            }
        }
    }

    let named_idx = camera_idx.saturating_sub(1);
    if let Some(cam_cfg) = game.cameras.get(named_idx).or_else(|| game.cameras.first()) {
        let active = vsdbox_render::apply_camera_follow(cam_cfg, &snap);
        set_camera_projection(&mut cam_proj, active.ortho, active.fov);
        let target_tf = Transform::from_xyz(active.at.x, active.at.y, active.at.z)
            .looking_at(Vec3::new(active.look.x, active.look.y, active.look.z), Vec3::Y);
        if let Some(smooth) = cam_cfg.smooth.filter(|&s| s > 0.0 && initialized) {
            let alpha = 1.0 - (-smooth * dt).exp();
            cam_tf.translation = cam_tf.translation.lerp(target_tf.translation, alpha);
            cam_tf.rotation = cam_tf.rotation.slerp(target_tf.rotation, alpha);
        } else {
            *cam_tf = target_tf;
        }
        sim.cam_initialized = true;
    }
}

#[allow(clippy::too_many_arguments)]
fn update_vfx_and_atmosphere(
    launcher: Res<LauncherState>,
    sim: Res<SimState>,
    time: Res<Time>,
    mut commands: Commands,
    mut shake: ResMut<CameraShakeState>,
    mut hitstop: ResMut<HitstopState>,
    mut registry: ResMut<AssetRegistry>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut cam_q: Query<
        (&Camera, &mut Transform, &GlobalTransform),
        (
            With<MainCamera>,
            Without<VfxParticle>,
            Without<AmbientWeatherParticle>,
            Without<FpsViewmodel>,
        ),
    >,
    mut vm_q: Query<
        (&mut Transform, &mut Visibility),
        (
            With<FpsViewmodel>,
            Without<MainCamera>,
            Without<VfxParticle>,
            Without<AmbientWeatherParticle>,
        ),
    >,
    mut vfx_q: Query<
        (Entity, &mut Transform, &mut VfxParticle),
        (
            Without<MainCamera>,
            Without<AmbientWeatherParticle>,
            Without<FpsViewmodel>,
        ),
    >,
    mut flash_q: Query<(Entity, &mut PointLight, &mut VfxFlashLight)>,
    mut weather_q: Query<
        (&mut Transform, &mut AmbientWeatherParticle),
        (
            Without<MainCamera>,
            Without<VfxParticle>,
            Without<FpsViewmodel>,
        ),
    >,
    mut text_q: Query<
        (Entity, &mut Node, &mut FloatingTextPopup),
        (Without<HealthbarFrameUi>, Without<HealthbarFillUi>),
    >,
    mut hb_frame_q: Query<
        &mut Node,
        (
            With<HealthbarFrameUi>,
            Without<FloatingTextPopup>,
            Without<HealthbarFillUi>,
        ),
    >,
    mut hb_fill_q: Query<
        (&mut Node, &mut BackgroundColor),
        (
            With<HealthbarFillUi>,
            Without<FloatingTextPopup>,
            Without<HealthbarFrameUi>,
        ),
    >,
) {
    // Sync FPS 3D weapon viewmodel visibility, bobbing, and recoil kickback
    let show_vm = launcher.screen == AppScreen::Playing
        && !launcher.paused
        && sim.is_fps
        && sim.camera_idx == 0;
    if let Ok((mut vm_tf, mut vm_vis)) = vm_q.single_mut() {
        *vm_vis = if show_vm {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if show_vm {
            let bob_x = sim.viewmodel_bob.sin() * 0.012;
            let bob_y = (sim.viewmodel_bob * 2.0).cos().abs() * -0.014;
            let rec = sim.viewmodel_recoil;
            vm_tf.translation = Vec3::new(
                0.26 + bob_x,
                -0.23 + bob_y + rec * 0.02,
                -0.46 + rec * 0.085,
            );
            vm_tf.rotation = Quat::from_rotation_x(rec * 0.14);
        }
    }

    if launcher.screen != AppScreen::Playing || launcher.paused {
        return;
    }
    let dt = time.delta_secs().min(0.05);
    let elapsed = time.elapsed_secs();

    if hitstop.time_left > 0.0 {
        hitstop.time_left = (hitstop.time_left - dt).max(0.0);
    }

    // 1. Damped procedural camera shake
    let mut cam_pos = Vec3::ZERO;
    if let Ok((camera, mut cam_tf, cam_gtf)) = cam_q.single_mut() {
        if shake.time_left > 0.0 {
            shake.time_left = (shake.time_left - dt).max(0.0);
            shake.phase += dt * 44.0;
            let norm_t = if shake.total_dur > 1e-4 {
                (shake.time_left / shake.total_dur).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let amp = shake.intensity * norm_t * norm_t;
            let ox = (shake.phase * 1.13).sin() * amp * 0.28;
            let oy = (shake.phase * 1.71).cos() * amp * 0.24;
            let roll = (shake.phase * 0.92).sin() * amp * 0.025;
            let right = cam_tf.right().as_vec3();
            let up = cam_tf.up().as_vec3();
            cam_tf.translation += right * ox + up * oy;
            cam_tf.rotation *= Quat::from_rotation_z(roll);
            if shake.time_left <= 0.0 {
                shake.intensity = 0.0;
            }
        }
        cam_pos = cam_tf.translation;

        // 1b. Project and rise floating combat/score text popups
        let mut expired_texts = Vec::new();
        for (ent, mut node, mut ft) in &mut text_q {
            ft.age += dt;
            if ft.age >= ft.max_age {
                expired_texts.push(ent);
                continue;
            }
            let wp = ft.world_pos + Vec3::Y * (ft.age * 1.45);
            if let Ok(screen) = camera.world_to_viewport(cam_gtf, wp) {
                node.left = Val::Px(screen.x - 36.0);
                node.top = Val::Px(screen.y - 14.0);
                node.display = Display::Flex;
            } else {
                node.display = Display::None;
            }
        }
        if !expired_texts.is_empty() {
            for ent in &expired_texts {
                commands.entity(*ent).despawn();
            }
            registry
                .floating_text_entities
                .retain(|e| !expired_texts.contains(e));
        }

        // 1c. Project floating 3D entity healthbars
        for hb in &registry.latest_healthbars {
            if let Some(&(frame_id, fill_id)) = registry.healthbar_entities.get(&hb.entity_id) {
                let wp = Vec3::new(
                    hb.position[0],
                    hb.position[1] + hb.y_offset,
                    hb.position[2],
                );
                if let Ok(mut fnode) = hb_frame_q.get_mut(frame_id) {
                    if let Ok(screen) = camera.world_to_viewport(cam_gtf, wp) {
                        fnode.left = Val::Px(screen.x - 34.0);
                        fnode.top = Val::Px(screen.y - 5.0);
                        fnode.display = Display::Flex;
                    } else {
                        fnode.display = Display::None;
                    }
                }
                if let Ok((mut fill_node, mut fill_bg)) = hb_fill_q.get_mut(fill_id) {
                    let pct = if hb.max > 0.0 {
                        (hb.cur / hb.max).clamp(0.0, 1.0) * 100.0
                    } else {
                        0.0
                    };
                    fill_node.width = Val::Percent(pct);
                    fill_bg.0 = Color::srgb(hb.color[0], hb.color[1], hb.color[2]);
                }
            }
        }
    }

    // 2. Step and despawn VFX particles & shockwave rings
    let mut expired = Vec::new();
    for (ent, mut tf, mut p) in &mut vfx_q {
        p.age += dt;
        if p.age >= p.max_age {
            expired.push(ent);
            continue;
        }
        let t = (p.age / p.max_age).clamp(0.0, 1.0);
        p.vel.y -= p.gravity * dt;
        tf.translation += p.vel * dt;
        let sc = p.start_scale + (p.end_scale - p.start_scale) * t;
        if p.is_ring {
            tf.scale = Vec3::new(sc, (0.28 * (1.0 - t)).max(0.02), sc);
        } else {
            tf.scale = Vec3::splat(sc.max(0.01));
        }
    }

    // 3. Decay and despawn transient explosion flash lights
    for (ent, mut pl, mut fl) in &mut flash_q {
        fl.age += dt;
        if fl.age >= fl.max_age {
            expired.push(ent);
            continue;
        }
        let t = (1.0 - fl.age / fl.max_age).clamp(0.0, 1.0);
        pl.intensity = fl.peak_intensity * t * t;
    }

    if !expired.is_empty() {
        for ent in &expired {
            commands.entity(*ent).despawn();
        }
        registry.vfx_entities.retain(|e| !expired.contains(e));
    }

    // 4. Gently animate ambient weather particles around the camera
    for (mut tf, mut wp) in &mut weather_q {
        let sway = if wp.is_rain {
            Vec3::ZERO
        } else {
            Vec3::new(
                (elapsed * 0.9 + wp.phase).sin() * 0.45,
                (elapsed * 0.6 + wp.phase * 1.3).cos() * 0.22,
                (elapsed * 0.8 + wp.phase * 0.7).cos() * 0.45,
            )
        };
        let vel = wp.vel;
        wp.offset += (vel + sway) * dt;
        // Wrap offsets cleanly inside a 30x16x30 volume centered on the camera
        wp.offset.x = (wp.offset.x + 15.0).rem_euclid(30.0) - 15.0;
        wp.offset.y = (wp.offset.y + 6.0).rem_euclid(16.0) - 6.0;
        wp.offset.z = (wp.offset.z + 15.0).rem_euclid(30.0) - 15.0;
        tf.translation = cam_pos + wp.offset;
    }

    // 5. Living materials: subtle animated water shimmer & emissive neon breathing
    for (mat_h, kind, base_em) in &registry.living_materials {
        if let Some(mut mat) = materials.get_mut(mat_h) {
            match kind {
                LivingMatKind::Water => {
                    let wave = (elapsed * 2.1).sin() * 0.5 + 0.5;
                    mat.perceptual_roughness = 0.88 + 0.14 * wave;
                    mat.emissive = LinearRgba::rgb(
                        base_em.red + 0.015 * wave,
                        base_em.green + 0.045 * wave,
                        base_em.blue + 0.065 * wave,
                    );
                }
                LivingMatKind::EmissivePulse => {
                    let pulse = 0.88 + 0.22 * (elapsed * 3.4).sin();
                    mat.emissive = LinearRgba::rgb(
                        base_em.red * pulse,
                        base_em.green * pulse,
                        base_em.blue * pulse,
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_hud(
    launcher: Res<LauncherState>,
    sim: Res<SimState>,
    mut tick_q: Query<
        &mut Text,
        (
            With<HudTickText>,
            Without<HudWidgetValueText>,
            Without<DialogueSpeakerText>,
            Without<DialogueBodyText>,
            Without<ToastBodyText>,
        ),
    >,
    mut val_q: Query<
        (&HudWidgetValueText, &mut Text),
        (
            Without<HudTickText>,
            Without<DialogueSpeakerText>,
            Without<DialogueBodyText>,
            Without<ToastBodyText>,
        ),
    >,
    mut dlg_spk_q: Query<
        &mut Text,
        (
            With<DialogueSpeakerText>,
            Without<HudTickText>,
            Without<HudWidgetValueText>,
            Without<DialogueBodyText>,
            Without<ToastBodyText>,
        ),
    >,
    mut dlg_body_q: Query<
        &mut Text,
        (
            With<DialogueBodyText>,
            Without<HudTickText>,
            Without<HudWidgetValueText>,
            Without<DialogueSpeakerText>,
            Without<ToastBodyText>,
        ),
    >,
    mut toast_body_q: Query<
        &mut Text,
        (
            With<ToastBodyText>,
            Without<HudTickText>,
            Without<HudWidgetValueText>,
            Without<DialogueSpeakerText>,
            Without<DialogueBodyText>,
        ),
    >,
    mut bar_q: Query<
        (&HudBarFill, &mut Node),
        (
            Without<HudBannerContainer>,
            Without<DialogueBoxUi>,
            Without<ToastBoxUi>,
        ),
    >,
    mut banner_q: Query<
        (&HudBannerContainer, &mut Node),
        (
            Without<HudBarFill>,
            Without<DialogueBoxUi>,
            Without<ToastBoxUi>,
        ),
    >,
    mut dlg_box_q: Query<
        &mut Node,
        (
            With<DialogueBoxUi>,
            Without<HudBarFill>,
            Without<HudBannerContainer>,
            Without<ToastBoxUi>,
        ),
    >,
    mut toast_box_q: Query<
        &mut Node,
        (
            With<ToastBoxUi>,
            Without<HudBarFill>,
            Without<HudBannerContainer>,
            Without<DialogueBoxUi>,
        ),
    >,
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

    // Sync runtime dialogue box (`dialogue(speaker, text, duration)`)
    let show_dlg = !launcher.paused && snap.dialogue.is_some();
    for mut node in &mut dlg_box_q {
        node.display = if show_dlg { Display::Flex } else { Display::None };
    }
    if let Some(ref dlg) = snap.dialogue {
        for mut txt in &mut dlg_spk_q {
            txt.0 = dlg.speaker.to_uppercase();
        }
        for mut txt in &mut dlg_body_q {
            txt.0 = dlg.text.clone();
        }
    }

    // Sync runtime toast pill (`toast(msg, duration)`)
    let show_toast = !launcher.paused && snap.toast.is_some();
    for mut node in &mut toast_box_q {
        node.display = if show_toast { Display::Flex } else { Display::None };
    }
    if let Some(ref t) = snap.toast {
        for mut txt in &mut toast_body_q {
            txt.0 = t.text.clone();
        }
    }
}

// ============================================================================
// MULTI-MATERIAL MESH & PROCEDURAL PBR TEXTURE BAKING (NORMAL + MR + CLEARCOAT)
// ============================================================================

fn build_part_submeshes(
    gm: &GeomMesh,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    game_textures: &[Handle<Image>],
    living_materials: &mut Vec<(Handle<StandardMaterial>, LivingMatKind, LinearRgba)>,
) -> Vec<(Handle<Mesh>, Handle<StandardMaterial>)> {
    let palette = gm.material_palette();
    let vnorms = gm.compute_vertex_normals();
    let bb = gm.aabb();
    let mut buckets: Vec<Vec<(usize, [u32; 3])>> = vec![Vec::new(); palette.len()];
    for (ti, &tri) in gm.triangles.iter().enumerate() {
        let mi = (gm.tri_materials.get(ti).copied().unwrap_or(0) as usize).min(palette.len() - 1);
        buckets[mi].push((ti, tri));
    }

    let mut out = Vec::new();
    for (mi, tris) in buckets.into_iter().enumerate() {
        if tris.is_empty() {
            continue;
        }
        let m = &palette[mi];
        let norm_uv_bounds = m.texture_id.map(|_| (bb.min, bb.max));
        let bevy_mesh = tris_to_bevy_mesh(
            &gm.positions,
            &gm.uvs,
            &vnorms,
            &tris,
            m.pattern_scale,
            norm_uv_bounds,
        );
        let mesh_h = meshes.add(bevy_mesh);
        let std_mat = build_standard_material(m, images, game_textures);
        let base_em = std_mat.emissive;
        let mat_h = materials.add(std_mat);

        if m.pattern == SurfacePattern::Water {
            living_materials.push((mat_h.clone(), LivingMatKind::Water, base_em));
        } else if m.emissive >= 0.85 {
            living_materials.push((mat_h.clone(), LivingMatKind::EmissivePulse, base_em));
        }
        out.push((mesh_h, mat_h));
    }
    out
}

fn build_standard_material(
    m: &Material,
    images: &mut Assets<Image>,
    game_textures: &[Handle<Image>],
) -> StandardMaterial {
    let ext_tex = m
        .texture_id
        .and_then(|tid| game_textures.get(tid as usize))
        .cloned();
    let has_ext = ext_tex.is_some();
    let alpha_mode = if m.opacity < 0.99 {
        AlphaMode::Blend
    } else if has_ext {
        AlphaMode::Mask(0.15)
    } else {
        AlphaMode::Opaque
    };
    let (base_tex, normal_tex, mr_tex, emissive_tex, use_mr_tex) = if let Some(tex_h) = ext_tex {
        (Some(tex_h), None, None, None, false)
    } else if m.pattern != SurfacePattern::Solid {
        let (albedo_img, normal_img, mr_img, em_img) =
            bake_pattern_textures(m.pattern, m.roughness, m.metallic);
        (
            Some(images.add(albedo_img)),
            Some(images.add(normal_img)),
            Some(images.add(mr_img)),
            em_img.map(|img| images.add(img)),
            true,
        )
    } else {
        (None, None, None, None, false)
    };
    let emissive_color = if emissive_tex.is_some() {
        LinearRgba::rgb(1.45, 1.45, 1.45)
    } else {
        LinearRgba::rgb(
            m.color[0] * m.emissive * 1.45,
            m.color[1] * m.emissive * 1.45,
            m.color[2] * m.emissive * 1.45,
        )
    };
    let clearcoat = m.clearcoat.clamp(0.0, 1.0);
    StandardMaterial {
        base_color: Color::srgba(m.color[0], m.color[1], m.color[2], m.opacity),
        base_color_texture: base_tex,
        normal_map_texture: normal_tex,
        metallic_roughness_texture: mr_tex,
        metallic: if use_mr_tex { 1.0 } else { m.metallic.clamp(0.0, 1.0) },
        perceptual_roughness: if use_mr_tex {
            1.0
        } else {
            m.roughness.clamp(0.06, 1.0)
        },
        clearcoat,
        clearcoat_perceptual_roughness: if clearcoat > 0.01 { 0.08 } else { 0.1 },
        emissive: emissive_color,
        emissive_texture: emissive_tex,
        alpha_mode,
        double_sided: has_ext,
        cull_mode: if has_ext {
            None
        } else {
            Some(bevy::render::render_resource::Face::Back)
        },
        ..default()
    }
}

fn tris_to_bevy_mesh(
    positions_src: &[[f32; 3]],
    uvs_src: &[[f32; 2]],
    vnorms: &[[f32; 3]],
    tris: &[(usize, [u32; 3])],
    uv_scale: f32,
    norm_uv_bounds: Option<([f32; 3], [f32; 3])>,
) -> Mesh {
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(tris.len() * 3);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(tris.len() * 3);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(tris.len() * 3);
    let mut indices: Vec<u32> = Vec::with_capacity(tris.len() * 3);
    let sc = uv_scale.max(0.05) * 0.25;
    let has_authored_uvs = !uvs_src.is_empty() && uvs_src.len() == positions_src.len();

    for &(ti, [i0, i1, i2]) in tris {
        let p0 = Vec3::from_array(positions_src[i0 as usize]);
        let p1 = Vec3::from_array(positions_src[i1 as usize]);
        let p2 = Vec3::from_array(positions_src[i2 as usize]);
        let face_n = (p1 - p0).cross(p2 - p0).normalize_or_zero();
        let base_vn = ti * 3;
        let corner_norms = if base_vn + 2 < vnorms.len() {
            [vnorms[base_vn], vnorms[base_vn + 1], vnorms[base_vn + 2]]
        } else {
            let na = face_n.to_array();
            [na, na, na]
        };
        let base = positions.len() as u32;

        let ax = face_n.x.abs();
        let ay = face_n.y.abs();
        let az = face_n.z.abs();
        let proj = |p: Vec3| -> [f32; 2] {
            if let Some((bmin, bmax)) = norm_uv_bounds {
                let sx = (bmax[0] - bmin[0]).max(1e-4);
                let sy = (bmax[1] - bmin[1]).max(1e-4);
                let sz = (bmax[2] - bmin[2]).max(1e-4);
                if az >= ax && az >= ay {
                    [(p.x - bmin[0]) / sx, 1.0 - (p.y - bmin[1]) / sy]
                } else if ay >= ax && ay >= az {
                    [(p.x - bmin[0]) / sx, (p.z - bmin[2]) / sz]
                } else {
                    [(p.z - bmin[2]) / sz, 1.0 - (p.y - bmin[1]) / sy]
                }
            } else if ay >= ax && ay >= az {
                [p.x * sc, p.z * sc]
            } else if ax >= az {
                [p.z * sc, p.y * sc]
            } else {
                [p.x * sc, p.y * sc]
            }
        };

        let corner_uvs = if has_authored_uvs {
            [uvs_src[i0 as usize], uvs_src[i1 as usize], uvs_src[i2 as usize]]
        } else {
            [proj(p0), proj(p1), proj(p2)]
        };

        for ((p, n_arr), uv) in [p0, p1, p2].into_iter().zip(corner_norms).zip(corner_uvs) {
            positions.push(p.to_array());
            normals.push(n_arr);
            uvs.push(uv);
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
    // Generate MikkTSpace vertex tangents so Bevy normal maps render crisp 3D surface relief
    let _ = mesh.generate_tangents();
    mesh
}

fn make_repeating_rgba_image(size: u32, data: Vec<u8>, srgb: bool) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        if srgb {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        },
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

/// Seamless periodic 2D value noise with integer period `period` so baked textures tile with zero seams.
fn tile_noise_2d(u: f32, v: f32, period: i32) -> f32 {
    let x = u * period as f32;
    let y = v * period as f32;
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let x0 = ix.rem_euclid(period);
    let y0 = iy.rem_euclid(period);
    let x1 = (x0 + 1).rem_euclid(period);
    let y1 = (y0 + 1).rem_euclid(period);
    let a = hash2(x0, y0);
    let b = hash2(x1, y0);
    let c = hash2(x0, y1);
    let d = hash2(x1, y1);
    let top = a + (b - a) * ux;
    let bot = c + (d - c) * ux;
    top + (bot - top) * uy
}

/// Bake seamless 256x256 PBR texture set: `(albedo_srgb, normal_linear, metallic_roughness_linear, emissive_opt)`.
fn bake_pattern_textures(
    pattern: SurfacePattern,
    base_rough: f32,
    base_metal: f32,
) -> (Image, Image, Image, Option<Image>) {
    const S: u32 = 256;
    let count = (S * S) as usize;
    let mut albedo = vec![255u8; count * 4];
    let mut mr = vec![255u8; count * 4];
    let mut heights = vec![0.5f32; count];
    let mut emissive = if matches!(pattern, SurfacePattern::Windows | SurfacePattern::Grid) {
        Some(vec![0u8; count * 4])
    } else {
        None
    };

    let base_r = base_rough.clamp(0.06, 0.98);
    let base_m = base_metal.clamp(0.0, 1.0);
    let bump_strength: f32 = match pattern {
        SurfacePattern::Brick | SurfacePattern::Hex | SurfacePattern::Grid => 2.6,
        SurfacePattern::Wood | SurfacePattern::Concrete | SurfacePattern::Windows => 1.9,
        SurfacePattern::Water | SurfacePattern::Sand => 1.5,
        SurfacePattern::Marble | SurfacePattern::Checker => 0.7,
        _ => 1.4,
    };

    for y in 0..S {
        for x in 0..S {
            let u = x as f32 / S as f32;
            let v = y as f32 / S as f32;
            let p_idx = (y * S + x) as usize;
            let idx = p_idx * 4;
            let (mut r, mut g, mut b) = (1.0f32, 1.0f32, 1.0f32);
            let mut rough = base_r;
            let mut metal = base_m;
            let mut h_val = 0.5f32;
            let mut em = [0.0f32; 3];

            match pattern {
                SurfacePattern::Asphalt => {
                    let g1 = tile_noise_2d(u, v, 16);
                    let g2 = tile_noise_2d(u, v, 48);
                    let puddle = tile_noise_2d(u, v, 4);
                    let grain = 0.76 + 0.28 * g1 + 0.14 * g2;
                    r = grain;
                    g = grain;
                    b = grain;
                    h_val = 0.35 + 0.45 * g1 + 0.20 * g2;
                    if puddle > 0.58 {
                        let wet = ((puddle - 0.58) / 0.42).clamp(0.0, 1.0);
                        let dark = 1.0 - 0.36 * wet;
                        r *= dark;
                        g *= dark;
                        b *= dark;
                        rough = base_r * (1.0 - wet) + 0.10 * wet;
                        h_val = h_val * (1.0 - wet) + 0.48 * wet;
                    } else {
                        rough = (base_r + 0.16 * (g2 - 0.5)).clamp(0.18, 0.94);
                    }
                }
                SurfacePattern::Grid => {
                    let fx = (u * 4.0).fract();
                    let fy = (v * 4.0).fract();
                    let d = fx.min(1.0 - fx).min(fy.min(1.0 - fy));
                    if d < 0.036 {
                        em = [0.22, 0.88, 1.0];
                        r = 1.0;
                        g = 1.0;
                        b = 1.0;
                        rough = 0.18;
                        h_val = 0.25;
                    } else if d < 0.075 {
                        r = 0.68;
                        g = 0.70;
                        b = 0.76;
                        h_val = 0.45;
                    } else {
                        let n = tile_noise_2d(u, v, 16);
                        let f = 0.84 + 0.10 * n;
                        r = f;
                        g = f;
                        b = (f * 1.03).min(1.0);
                        h_val = 0.72 + 0.04 * n;
                    }
                }
                SurfacePattern::Windows => {
                    let cx = (u * 8.0).floor() as i32;
                    let cy = (v * 8.0).floor() as i32;
                    let fx = (u * 8.0).fract();
                    let fy = (v * 8.0).fract();
                    if fx > 0.16 && fx < 0.84 && fy > 0.22 && fy < 0.78 {
                        let h = hash2(cx, cy);
                        h_val = 0.28;
                        rough = 0.12;
                        metal = base_m.max(0.25);
                        if h > 0.62 {
                            em = if h > 0.88 {
                                [1.0, 0.28, 0.68]
                            } else if h > 0.75 {
                                [0.22, 0.88, 1.0]
                            } else {
                                [1.0, 0.78, 0.35]
                            };
                            r = 0.92;
                            g = 0.92;
                            b = 0.96;
                        } else {
                            r = 0.42;
                            g = 0.46;
                            b = 0.54;
                        }
                    } else {
                        let n = tile_noise_2d(u, v, 32);
                        r = 0.76 + 0.08 * n;
                        g = 0.78 + 0.08 * n;
                        b = 0.83 + 0.08 * n;
                        rough = 0.72;
                        h_val = 0.82;
                    }
                }
                SurfacePattern::BrushedMetal => {
                    let s = tile_noise_2d(u, v * 4.0, 12);
                    let seam_x = (u * 2.0).fract();
                    let seam_y = (v * 2.0).fract();
                    let seam = seam_x < 0.02 || seam_y < 0.02;
                    let f = if seam { 0.52 } else { 0.84 + 0.20 * s };
                    r = f;
                    g = f;
                    b = f;
                    rough = if seam {
                        0.72
                    } else {
                        (base_r + (s - 0.5) * 0.14).clamp(0.10, 0.75)
                    };
                    h_val = if seam { 0.18 } else { 0.65 + 0.12 * s };
                }
                SurfacePattern::Carbon => {
                    let w = (((x / 4) + (y / 4)) & 1) == 0;
                    let f = if w { 1.0 } else { 0.64 };
                    r = f;
                    g = f;
                    b = f;
                    rough = if w {
                        (base_r * 0.72).max(0.12)
                    } else {
                        (base_r * 1.25).min(0.76)
                    };
                    h_val = if w { 0.75 } else { 0.38 };
                }
                SurfacePattern::Checker => {
                    let w = (((x / 32) + (y / 32)) & 1) == 0;
                    let f = if w { 1.0 } else { 0.36 };
                    r = f;
                    g = f;
                    b = f;
                    h_val = if w { 0.56 } else { 0.44 };
                }
                SurfacePattern::Concrete => {
                    let n1 = tile_noise_2d(u, v, 8);
                    let n2 = tile_noise_2d(u, v, 32);
                    let seam = (u * 2.0).fract() < 0.018 || (v * 2.0).fract() < 0.018;
                    let f = if seam {
                        0.62
                    } else {
                        0.78 + 0.22 * n1 + 0.10 * n2
                    };
                    r = f;
                    g = f;
                    b = f;
                    rough = (0.72 + 0.18 * n2).clamp(0.55, 0.96);
                    h_val = if seam {
                        0.15
                    } else {
                        0.55 + 0.22 * n1 + 0.15 * n2
                    };
                }
                SurfacePattern::Hex => {
                    let hx = u * 6.0;
                    let hy = v * 6.0;
                    let row = (hy * 1.1547).floor();
                    let rx = (hx + if (row as i32 & 1) != 0 { 0.5 } else { 0.0 }).fract() - 0.5;
                    let ry = (hy * 1.1547).fract() - 0.5;
                    let d = (rx.abs() * 1.15 + ry.abs() * 0.65).max(rx.abs());
                    if d > 0.44 {
                        r = 0.44;
                        g = 0.45;
                        b = 0.48;
                        rough = 0.78;
                        h_val = 0.18;
                    } else {
                        let bevel = (1.0 - (d / 0.44).powi(4)) * 0.16 + 0.88;
                        r = bevel;
                        g = bevel;
                        b = bevel;
                        h_val = 0.82 - (d / 0.44).powi(4) * 0.32;
                    }
                }
                SurfacePattern::Brick => {
                    let rows = 8.0;
                    let cols = 4.0;
                    let row_f = v * rows;
                    let row_i = row_f.floor() as i32;
                    let fy = row_f.fract();
                    let stagger = if (row_i & 1) != 0 { 0.5 } else { 0.0 };
                    let col_f = u * cols + stagger;
                    let col_i = (col_f.floor() as i32).rem_euclid(cols as i32);
                    let fx = col_f.fract();
                    let mortar = fx < 0.05 || fx > 0.95 || fy < 0.10 || fy > 0.90;
                    let grain = tile_noise_2d(u, v, 32);
                    if mortar {
                        r = 0.66 + 0.10 * grain;
                        g = 0.64 + 0.10 * grain;
                        b = 0.60 + 0.08 * grain;
                        rough = 0.95;
                        h_val = 0.15 + 0.08 * grain;
                    } else {
                        let bh = hash2(col_i, row_i.rem_euclid(rows as i32));
                        let shade = 0.76 + 0.30 * bh + 0.12 * (grain - 0.5);
                        r = (shade * (0.96 + 0.08 * bh)).min(1.0);
                        g = (shade * (0.92 + 0.06 * grain)).min(1.0);
                        b = (shade * 0.88).min(1.0);
                        rough = (base_r * 0.6 + 0.32 + 0.14 * grain).clamp(0.55, 0.92);
                        h_val = 0.76 + 0.14 * grain;
                    }
                }
                SurfacePattern::Wood => {
                    let planks = 4.0;
                    let pf = v * planks;
                    let pi = (pf.floor() as i32).rem_euclid(planks as i32);
                    let py = pf.fract();
                    let ph = hash2(pi, 19);
                    let warp = tile_noise_2d(u, v, 6) * 2.4;
                    let rings = ((v * std::f32::consts::TAU * 6.0 + warp).sin() * 0.5 + 0.5).powf(1.3);
                    let fine = tile_noise_2d(u, v, 32);
                    let seam = py < 0.032 || py > 0.968;
                    if seam {
                        r = 0.36;
                        g = 0.34;
                        b = 0.32;
                        rough = 0.88;
                        h_val = 0.14;
                    } else {
                        let shade = (0.74 + 0.28 * rings + 0.10 * (fine - 0.5)) * (0.88 + 0.22 * ph);
                        r = shade.min(1.0);
                        g = (shade * 0.97).min(1.0);
                        b = (shade * 0.92).min(1.0);
                        rough = (0.40 + 0.28 * (1.0 - rings)).clamp(0.28, 0.78);
                        h_val = 0.62 + 0.22 * rings + 0.08 * fine;
                    }
                }
                SurfacePattern::Grass => {
                    let m_n = tile_noise_2d(u, v, 4);
                    let mid = tile_noise_2d(u, v, 16);
                    let blade = tile_noise_2d(u, v, 48);
                    let lush = 0.72 + 0.30 * m_n + 0.16 * mid + 0.14 * (blade - 0.5);
                    r = (lush * (0.90 + 0.18 * m_n)).min(1.0);
                    g = (lush * 1.04).min(1.0);
                    b = (lush * 0.84).min(1.0);
                    rough = (0.78 + 0.16 * blade).clamp(0.68, 0.96);
                    h_val = 0.28 + 0.32 * mid + 0.40 * blade;
                }
                SurfacePattern::Water => {
                    let n1 = tile_noise_2d(u, v, 6);
                    let n2 = tile_noise_2d(u, v, 12);
                    let tau = std::f32::consts::TAU;
                    let w1 = (u * tau * 3.0 + v * tau * 2.0 + n1 * 2.4).sin();
                    let w2 = (u * -tau * 2.0 + v * tau * 4.0 + n2 * 2.0).cos();
                    let caustic = (w1 * w2).abs().powf(2.5);
                    let tint = 0.84 + 0.18 * (w1 * 0.5 + 0.5);
                    r = (tint * 0.90 + caustic * 0.12).min(1.0);
                    g = (tint * 0.98 + caustic * 0.16).min(1.0);
                    b = (tint * 1.06 + caustic * 0.18).min(1.0);
                    rough = (0.06 + 0.06 * (1.0 - w1 * w1)).clamp(0.05, 0.16);
                    h_val = 0.5 + 0.24 * w1 + 0.18 * w2;
                }
                SurfacePattern::Sand => {
                    let warp = tile_noise_2d(u, v, 4) * 2.2;
                    let tau = std::f32::consts::TAU;
                    let ripple = (u * tau * 4.0 + v * tau * 1.0 + warp).sin();
                    let grain = tile_noise_2d(u, v, 48);
                    let shade = 0.86 + 0.14 * ripple + 0.10 * (grain - 0.5);
                    r = shade.min(1.0);
                    g = (shade * 0.98).min(1.0);
                    b = (shade * 0.93).min(1.0);
                    rough = (0.80 + 0.12 * (grain - 0.5)).clamp(0.62, 0.95);
                    h_val = 0.5 + 0.32 * ripple + 0.12 * grain;
                }
                SurfacePattern::Marble => {
                    let fbm = tile_noise_2d(u, v, 4) * 0.65 + tile_noise_2d(u, v, 12) * 0.35;
                    let tau = std::f32::consts::TAU;
                    let vein = (u * tau * 2.0 + v * tau * 1.0 + fbm * 4.5).sin().abs();
                    let sharp = (1.0 - vein).powf(5.0);
                    let shade = (1.02 - 0.32 * sharp + 0.06 * (fbm - 0.5)).clamp(0.55, 1.0);
                    r = shade;
                    g = (shade * 0.99).min(1.0);
                    b = (shade * 0.97).min(1.0);
                    rough = (0.12 + 0.18 * sharp).clamp(0.08, 0.35);
                    h_val = 0.65 - 0.16 * sharp + 0.08 * fbm;
                }
                SurfacePattern::Solid => {}
            }

            heights[p_idx] = h_val;
            albedo[idx] = (r.clamp(0.0, 1.0) * 255.0) as u8;
            albedo[idx + 1] = (g.clamp(0.0, 1.0) * 255.0) as u8;
            albedo[idx + 2] = (b.clamp(0.0, 1.0) * 255.0) as u8;
            albedo[idx + 3] = 255;

            // glTF / Bevy MetallicRoughness convention: G = roughness, B = metallic (linear)
            mr[idx] = 255;
            mr[idx + 1] = (rough.clamp(0.04, 1.0) * 255.0) as u8;
            mr[idx + 2] = (metal.clamp(0.0, 1.0) * 255.0) as u8;
            mr[idx + 3] = 255;

            if let Some(ref mut ebuf) = emissive {
                ebuf[idx] = (em[0].clamp(0.0, 1.0) * 255.0) as u8;
                ebuf[idx + 1] = (em[1].clamp(0.0, 1.0) * 255.0) as u8;
                ebuf[idx + 2] = (em[2].clamp(0.0, 1.0) * 255.0) as u8;
                ebuf[idx + 3] = 255;
            }
        }
    }

    // Bake seamless wrapping Sobel tangent-space Normal Map (linear Rgba8Unorm)
    let mut normal_buf = vec![255u8; count * 4];
    let si = S as i32;
    for y in 0..S {
        let ym = ((y as i32 - 1).rem_euclid(si)) as u32;
        let yp = ((y as i32 + 1).rem_euclid(si)) as u32;
        for x in 0..S {
            let xm = ((x as i32 - 1).rem_euclid(si)) as u32;
            let xp = ((x as i32 + 1).rem_euclid(si)) as u32;
            let h = |xx: u32, yy: u32| heights[(yy * S + xx) as usize];
            let gx = (h(xp, ym) + 2.0 * h(xp, y) + h(xp, yp))
                - (h(xm, ym) + 2.0 * h(xm, y) + h(xm, yp));
            let gy = (h(xm, yp) + 2.0 * h(x, yp) + h(xp, yp))
                - (h(xm, ym) + 2.0 * h(x, ym) + h(xp, ym));
            let n = Vec3::new(-gx * bump_strength, -gy * bump_strength, 1.0).normalize();
            let idx = ((y * S + x) * 4) as usize;
            normal_buf[idx] = ((n.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
            normal_buf[idx + 1] = ((n.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
            normal_buf[idx + 2] = ((n.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
            normal_buf[idx + 3] = 255;
        }
    }

    (
        make_repeating_rgba_image(S, albedo, true),
        make_repeating_rgba_image(S, normal_buf, false),
        make_repeating_rgba_image(S, mr, false),
        emissive.map(|buf| make_repeating_rgba_image(S, buf, true)),
    )
}
