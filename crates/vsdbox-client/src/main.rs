mod library;

use bevy::app::AppExit;
use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::input::ButtonState;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use clap::Parser;
use library::{EntryKind, GameLibrary};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use vsdbox_abi::{InputFrame, TelemetryValue};
use vsdbox_dsl::ir::{CompiledGame, PlayerMode};
use vsdbox_geom::{GeomMesh, Material, SurfacePattern};
use vsdbox_sim::LiveSession;

#[derive(Parser)]
#[command(
    name = "vsdbox-client",
    version,
    about = "Native Desktop Bevy Launcher & Player for .vsd / .vsdpkg games"
)]
struct ClientArgs {
    /// Optional path to a .vsd or .vsdpkg file to launch directly (omit to open the Library Launcher)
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
    AddPath,
    NewMod,
}

#[derive(Resource)]
struct LauncherState {
    screen: AppScreen,
    paused: bool,
    modal: ModalKind,
    input_buffer: String,
    library: GameLibrary,
    selected_idx: Option<usize>,
    status_toast: String,
    ui_dirty: bool,
    active_file: Option<PathBuf>,
    watch: bool,
    last_modified: Option<SystemTime>,
    watch_timer: Timer,
}

#[derive(Resource)]
struct SimState {
    session: Option<LiveSession>,
    status_banner: String,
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

#[derive(Component)]
struct UiRoot;

#[derive(Component)]
struct HudText;

#[derive(Component)]
struct SimVisualEntity;

#[derive(Component)]
struct MainCamera;

#[derive(Component)]
struct SunLight;

#[derive(Component, Clone)]
enum UiAction {
    SelectEntry(usize),
    PlaySelected,
    VerifySelected,
    PackSelected,
    RemoveSelected,
    OpenAddModal,
    OpenNewModModal,
    ScanExamples,
    AddCandidate(PathBuf),
    ConfirmModal,
    CancelModal,
    ResumeGame,
    RestartGame,
    SwitchCamera,
    BackToLibrary,
    QuitApp,
}

// Theme palette
const BG_ROOT: Color = Color::srgb(0.045, 0.065, 0.115);
const BG_PANEL: Color = Color::srgb(0.075, 0.105, 0.175);
const BG_CARD: Color = Color::srgb(0.11, 0.15, 0.235);
const BG_CARD_SEL: Color = Color::srgb(0.14, 0.24, 0.39);
const BG_HEADER: Color = Color::srgb(0.06, 0.085, 0.145);
const BTN_PRIMARY: Color = Color::srgb(0.06, 0.65, 0.45);
const BTN_ACCENT: Color = Color::srgb(0.08, 0.48, 0.78);
const BTN_WARN: Color = Color::srgb(0.80, 0.50, 0.10);
const BTN_PURPLE: Color = Color::srgb(0.45, 0.28, 0.78);
const BTN_DANGER: Color = Color::srgb(0.72, 0.18, 0.22);
const BTN_NEUTRAL: Color = Color::srgb(0.18, 0.23, 0.32);
const TEXT_MUTED: Color = Color::srgb(0.62, 0.70, 0.82);

fn main() {
    let args = ClientArgs::parse();
    let mut library = GameLibrary::load_or_init();

    let (initial_screen, active_file, selected_idx, last_modified, toast) =
        if let Some(file) = args.file {
            let mtime = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
            let sel = match library.add_path(&file) {
                Ok((_, idx)) => Some(idx),
                Err(_) => (!library.entries.is_empty()).then_some(0),
            };
            (
                AppScreen::Playing,
                Some(file),
                sel,
                mtime,
                "Loaded game from CLI".to_string(),
            )
        } else {
            let sel = (!library.entries.is_empty()).then_some(0);
            let msg = format!(
                "Library ready — {} games/mods loaded ({})",
                library.entries.len(),
                library.store_path.display()
            );
            (AppScreen::Library, None, sel, None, msg)
        };

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "vsdbox — Desktop Launcher & Player".to_string(),
                resolution: (1280u32, 760u32).into(),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(LauncherState {
            screen: initial_screen,
            paused: false,
            modal: ModalKind::None,
            input_buffer: String::new(),
            library,
            selected_idx,
            status_toast: toast,
            ui_dirty: true,
            active_file,
            watch: args.watch,
            last_modified,
            watch_timer: Timer::new(Duration::from_millis(250), TimerMode::Repeating),
        })
        .insert_resource(SimState {
            session: None,
            status_banner: "Ready".to_string(),
            camera_idx: 0,
            yaw: 0.0,
            pitch: -0.10,
            is_fps: false,
        })
        .init_resource::<AssetRegistry>()
        .init_resource::<PendingUiActions>()
        .add_systems(Startup, setup_scene)
        .add_systems(
            Update,
            (
                handle_text_input,
                handle_ui_buttons,
                handle_shortcuts,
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
    mut fixed_time: ResMut<Time<Fixed>>,
) {
    clear_color.0 = BG_ROOT;

    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(16.0, 12.0, 16.0).looking_at(Vec3::ZERO, Vec3::Y),
        MainCamera,
    ));

    commands.spawn((
        DirectionalLight {
            illuminance: 12_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(12.0, 24.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
        SunLight,
    ));

    if launcher.screen == AppScreen::Playing {
        if let Some(file) = launcher.active_file.clone() {
            load_game_into_scene(
                &file,
                &mut commands,
                &mut sim,
                &mut registry,
                &mut meshes,
                &mut materials,
                &mut images,
                &mut clear_color,
                &mut fixed_time,
            );
        }
    }
    launcher.ui_dirty = true;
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
    clear_color.0 = BG_ROOT;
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
    fixed_time: &mut Time<Fixed>,
) {
    clear_active_scene(commands, sim, registry, clear_color);
    sim.camera_idx = 0;
    sim.yaw = 0.0;
    sim.pitch = -0.08;

    let fname = path.display().to_string();
    let is_pkg = EntryKind::from_path(path) == Some(EntryKind::Vsdpkg);

    let (game, pkg_badge) = if is_pkg {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                sim.status_banner = format!("READ ERROR: {}", e);
                return;
            }
        };
        match vsdbox_dsl::pkg::unpack_vsdpkg(&bytes) {
            Ok((manifest, g, _glb)) => (g, format!("[vsdpkg {}]", manifest.verdict)),
            Err(e) => {
                sim.status_banner = format!("PKG ERROR: {}", e);
                return;
            }
        }
    } else {
        let src = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                sim.status_banner = format!("READ ERROR: {}", e);
                return;
            }
        };
        match vsdbox_dsl::compile_source(&src, Some(&fname)) {
            Ok(g) => (g, String::new()),
            Err(diags) => {
                let first = diags
                    .first()
                    .map(|d| format!("[{}] L{:?}: {}", d.code, d.line, d.message))
                    .unwrap_or_else(|| "compile error".to_string());
                sim.status_banner = format!("COMPILE ERROR: {}", first);
                return;
            }
        }
    };

    let session = match LiveSession::new(&game, game.world.seed) {
        Ok(s) => s,
        Err(e) => {
            sim.status_banner = format!("INIT ERROR [{}]: {}", e.code, e.details);
            return;
        }
    };

    fixed_time.set_timestep_hz(game.world.tick_hz.max(1) as f64);

    clear_color.0 = match game.world.sky.as_str() {
        "sunset" => Color::srgb(0.85, 0.45, 0.28),
        "night" => Color::srgb(0.025, 0.035, 0.085),
        "studio" => Color::srgb(0.28, 0.31, 0.36),
        _ => Color::srgb(0.45, 0.72, 0.95),
    };

    for (name, gm) in &game.parts {
        let subs = build_part_submeshes(gm, meshes, materials, images);
        registry.part_meshes.insert(name.clone(), subs);
    }

    for l in &game.lights {
        let ent = commands
            .spawn((
                PointLight {
                    color: Color::srgb(l.color[0], l.color[1], l.color[2]),
                    intensity: l.intensity * 60_000.0,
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

    sim.status_banner = format!(
        "{} ({} Hz) {}",
        game.world.title, game.world.tick_hz, pkg_badge
    );
    sim.session = Some(session);
}

// ============================================================================
// UI REBUILD & INTERACTION SYSTEMS
// ============================================================================

fn rebuild_ui_when_dirty(
    mut commands: Commands,
    mut launcher: ResMut<LauncherState>,
    sim: Res<SimState>,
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
        AppScreen::Library => spawn_library_ui(&mut commands, &launcher),
        AppScreen::Playing => spawn_playing_ui(&mut commands, &launcher, &sim),
    }
}

fn spawn_button(
    parent: &mut ChildSpawnerCommands,
    label: &str,
    bg: Color,
    action: UiAction,
    font_size: f32,
) {
    parent
        .spawn((
            Node {
                padding: UiRect::axes(Val::Px(14.0), Val::Px(8.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(bg),
        ))
        .observe(
            move |_: On<PointerClick>, mut pending: ResMut<PendingUiActions>| {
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
                TextColor(Color::WHITE),
            ));
        });
}

fn spawn_library_ui(commands: &mut Commands, launcher: &LauncherState) {
    let total = launcher.library.entries.len();

    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            BackgroundColor(BG_ROOT),
            UiRoot,
        ))
        .with_children(|root| {
            // 1. Top Header Bar
            root.spawn((
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(20.0), Val::Px(14.0)),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(BG_HEADER),
            ))
            .with_children(|hdr| {
                hdr.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(2.0),
                    ..default()
                })
                .with_children(|brand| {
                    brand.spawn((
                        Text::new("VSDBOX  |  DESKTOP LAUNCHER"),
                        TextFont {
                            font_size: FontSize::Px(22.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.22, 0.78, 0.98)),
                    ));
                    brand.spawn((
                        Text::new(format!(
                            "{} games & mods in library  •  Deterministic 3D Sandbox",
                            total
                        )),
                        TextFont {
                            font_size: FontSize::Px(13.0),
                            ..default()
                        },
                        TextColor(TEXT_MUTED),
                    ));
                });

                hdr.spawn(Node {
                    column_gap: Val::Px(10.0),
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|btns| {
                    spawn_button(btns, "+ Add Game / Mod", BTN_ACCENT, UiAction::OpenAddModal, 14.0);
                    spawn_button(btns, "+ New Mod", BTN_PURPLE, UiAction::OpenNewModModal, 14.0);
                    spawn_button(btns, "Scan examples/", BTN_NEUTRAL, UiAction::ScanExamples, 14.0);
                    spawn_button(btns, "Quit", BTN_DANGER, UiAction::QuitApp, 14.0);
                });
            });

            // 2. Main 2-Column Body
            root.spawn(Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                padding: UiRect::all(Val::Px(18.0)),
                column_gap: Val::Px(18.0),
                ..default()
            })
            .with_children(|body| {
                // Left column: Games & Mods List
                body.spawn((
                    Node {
                        width: Val::Percent(52.0),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::all(Val::Px(14.0)),
                        row_gap: Val::Px(8.0),
                        overflow: Overflow::clip_y(),
                        ..default()
                    },
                    BackgroundColor(BG_PANEL),
                ))
                .with_children(|list| {
                    list.spawn((
                        Text::new("GAMES & MODS LIBRARY"),
                        TextFont {
                            font_size: FontSize::Px(14.0),
                            ..default()
                        },
                        TextColor(TEXT_MUTED),
                    ));

                    if launcher.library.entries.is_empty() {
                        list.spawn((
                            Text::new("No games or mods yet. Click '+ Add Game / Mod', '+ New Mod', or 'Scan examples/'."),
                            TextFont {
                                font_size: FontSize::Px(15.0),
                                ..default()
                            },
                            TextColor(TEXT_MUTED),
                        ));
                    } else {
                        for (idx, entry) in launcher.library.entries.iter().enumerate() {
                            let is_sel = launcher.selected_idx == Some(idx);
                            let card_bg = if is_sel { BG_CARD_SEL } else { BG_CARD };
                            let (badge_txt, badge_col) = match entry.verdict.as_deref() {
                                Some("PASS") => ("[PASS]", Color::srgb(0.20, 0.85, 0.55)),
                                Some("FAIL") => ("[FAIL]", Color::srgb(0.95, 0.35, 0.35)),
                                _ => ("[NEW]", TEXT_MUTED),
                            };
                            let file_name = entry
                                .path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("game.vsd");

                            list.spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    padding: UiRect::axes(Val::Px(12.0), Val::Px(10.0)),
                                    justify_content: JustifyContent::SpaceBetween,
                                    align_items: AlignItems::Center,
                                    ..default()
                                },
                                BackgroundColor(card_bg),
                            ))
                            .observe(
                                move |_: On<PointerClick>,
                                      mut pending: ResMut<PendingUiActions>| {
                                    pending.0.push(UiAction::SelectEntry(idx));
                                },
                            )
                            .with_children(|row| {
                                row.spawn(Node {
                                    flex_direction: FlexDirection::Column,
                                    row_gap: Val::Px(2.0),
                                    ..default()
                                })
                                .with_children(|col| {
                                    col.spawn((
                                        Text::new(entry.title.clone()),
                                        TextFont {
                                            font_size: FontSize::Px(16.0),
                                            ..default()
                                        },
                                        TextColor(Color::WHITE),
                                    ));
                                    col.spawn((
                                        Text::new(format!(
                                            "{}  •  {}  •  {} parts  •  {} Hz",
                                            file_name,
                                            entry.kind.label(),
                                            entry.parts_count,
                                            entry.tick_hz
                                        )),
                                        TextFont {
                                            font_size: FontSize::Px(12.0),
                                            ..default()
                                        },
                                        TextColor(TEXT_MUTED),
                                    ));
                                });

                                row.spawn((
                                    Text::new(badge_txt),
                                    TextFont {
                                        font_size: FontSize::Px(13.0),
                                        ..default()
                                    },
                                    TextColor(badge_col),
                                ));
                            });
                        }
                    }
                });

                // Right column: Selected Game Inspector & Actions
                body.spawn((
                    Node {
                        width: Val::Percent(48.0),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::all(Val::Px(20.0)),
                        row_gap: Val::Px(14.0),
                        ..default()
                    },
                    BackgroundColor(BG_PANEL),
                ))
                .with_children(|detail| {
                    if let Some(entry) = launcher
                        .selected_idx
                        .and_then(|i| launcher.library.entries.get(i))
                    {
                        detail.spawn((
                            Text::new(entry.title.clone()),
                            TextFont {
                                font_size: FontSize::Px(24.0),
                                ..default()
                            },
                            TextColor(Color::WHITE),
                        ));
                        detail.spawn((
                            Text::new(format!("Path: {}", entry.path.display())),
                            TextFont {
                                font_size: FontSize::Px(13.0),
                                ..default()
                            },
                            TextColor(TEXT_MUTED),
                        ));

                        // Metadata box
                        detail
                            .spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    flex_direction: FlexDirection::Column,
                                    padding: UiRect::all(Val::Px(14.0)),
                                    row_gap: Val::Px(6.0),
                                    ..default()
                                },
                                BackgroundColor(BG_CARD),
                            ))
                            .with_children(|meta| {
                                meta.spawn((
                                    Text::new(format!(
                                        "Format: {}   |   Tick Rate: {} Hz   |   Sky: {}",
                                        entry.kind.label(),
                                        entry.tick_hz,
                                        entry.sky
                                    )),
                                    TextFont {
                                        font_size: FontSize::Px(14.0),
                                        ..default()
                                    },
                                    TextColor(Color::WHITE),
                                ));
                                meta.spawn((
                                    Text::new(format!(
                                        "3D Parts: {}   |   Entities: {}   |   WASM: {} bytes",
                                        entry.parts_count, entry.entities_count, entry.wasm_bytes
                                    )),
                                    TextFont {
                                        font_size: FontSize::Px(14.0),
                                        ..default()
                                    },
                                    TextColor(TEXT_MUTED),
                                ));
                                let ver_line = match (&entry.verdict, &entry.last_verify_summary) {
                                    (_, Some(sum)) => format!("Verification: {}", sum),
                                    (Some(v), None) => format!("Verification: {}", v),
                                    (None, None) => "Verification: Not run yet (click VERIFY)".to_string(),
                                };
                                meta.spawn((
                                    Text::new(ver_line),
                                    TextFont {
                                        font_size: FontSize::Px(14.0),
                                        ..default()
                                    },
                                    TextColor(match entry.verdict.as_deref() {
                                        Some("PASS") => Color::srgb(0.25, 0.90, 0.58),
                                        Some("FAIL") => Color::srgb(0.95, 0.40, 0.40),
                                        _ => Color::srgb(0.90, 0.80, 0.40),
                                    }),
                                ));
                                if let Some(err) = &entry.last_error {
                                    meta.spawn((
                                        Text::new(format!("Last error: {}", err)),
                                        TextFont {
                                            font_size: FontSize::Px(13.0),
                                            ..default()
                                        },
                                        TextColor(Color::srgb(0.98, 0.48, 0.48)),
                                    ));
                                }
                            });

                        // Primary Action Row
                        detail
                            .spawn(Node {
                                column_gap: Val::Px(10.0),
                                flex_wrap: FlexWrap::Wrap,
                                row_gap: Val::Px(10.0),
                                ..default()
                            })
                            .with_children(|acts| {
                                spawn_button(acts, "  PLAY  ", BTN_PRIMARY, UiAction::PlaySelected, 17.0);
                                spawn_button(acts, "VERIFY", BTN_WARN, UiAction::VerifySelected, 15.0);
                                if entry.kind == EntryKind::Vsd {
                                    spawn_button(
                                        acts,
                                        "PACK .vsdpkg",
                                        BTN_PURPLE,
                                        UiAction::PackSelected,
                                        15.0,
                                    );
                                }
                                spawn_button(acts, "REMOVE", BTN_DANGER, UiAction::RemoveSelected, 15.0);
                            });

                        // Controls cheatsheet
                        detail.spawn((
                            Text::new(
                                "In-Game Controls:\n  WASD / Arrows: Move   |   Space: Jump\n  Left Click / F: Fire   |   Right Drag / Arrows: Aim\n  E: Use / Defuse   |   Q: Switch Weapon / Alt\n  C: Switch Camera   |   R: Restart   |   ESC: Pause / Library",
                            ),
                            TextFont {
                                font_size: FontSize::Px(13.0),
                                ..default()
                            },
                            TextColor(TEXT_MUTED),
                        ));
                    } else {
                        detail.spawn((
                            Text::new("Select a game or mod from the list to inspect, verify, pack, or play."),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..default()
                            },
                            TextColor(TEXT_MUTED),
                        ));
                    }
                });
            });

            // 3. Footer Status Bar
            root.spawn((
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(20.0), Val::Px(10.0)),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(BG_HEADER),
            ))
            .with_children(|ftr| {
                ftr.spawn((
                    Text::new(launcher.status_toast.clone()),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.85, 0.92, 1.0)),
                ));
                ftr.spawn((
                    Text::new("Up/Down: Select  |  Enter: Play  |  A: Add  |  N: New Mod"),
                    TextFont {
                        font_size: FontSize::Px(12.0),
                        ..default()
                    },
                    TextColor(TEXT_MUTED),
                ));
            });

            // 4. Optional Modal Overlay (Add Game/Mod or Create New Mod)
            if launcher.modal != ModalKind::None {
                let (title, hint, confirm_lbl) = match launcher.modal {
                    ModalKind::AddPath => (
                        "Add Game or Mod (.vsd / .vsdpkg / folder)",
                        "Type a file or folder path (e.g. examples/07_cs_dust_tactical.vsd) and press Enter:",
                        "Add to Library",
                    ),
                    ModalKind::NewMod => (
                        "Create New Starter Mod",
                        "Enter a title for your new verified .vsd mod (saved in ~/.vsdbox/mods/):",
                        "Create & Verify",
                    ),
                    ModalKind::None => unreachable!(),
                };
                let candidates = if launcher.modal == ModalKind::AddPath {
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
                    BackgroundColor(Color::srgba(0.01, 0.02, 0.05, 0.80)),
                ))
                .with_children(|overlay| {
                    overlay
                        .spawn((
                            Node {
                                width: Val::Px(620.0),
                                flex_direction: FlexDirection::Column,
                                padding: UiRect::all(Val::Px(22.0)),
                                row_gap: Val::Px(12.0),
                                ..default()
                            },
                            BackgroundColor(BG_PANEL),
                        ))
                        .with_children(|box_ui| {
                            box_ui.spawn((
                                Text::new(title),
                                TextFont {
                                    font_size: FontSize::Px(20.0),
                                    ..default()
                                },
                                TextColor(Color::WHITE),
                            ));
                            box_ui.spawn((
                                Text::new(hint),
                                TextFont {
                                    font_size: FontSize::Px(13.0),
                                    ..default()
                                },
                                TextColor(TEXT_MUTED),
                            ));

                            // Live text input box
                            box_ui
                                .spawn((
                                    Node {
                                        width: Val::Percent(100.0),
                                        padding: UiRect::all(Val::Px(12.0)),
                                        ..default()
                                    },
                                    BackgroundColor(BG_ROOT),
                                ))
                                .with_children(|inp| {
                                    inp.spawn((
                                        Text::new(format!("{}_", launcher.input_buffer)),
                                        TextFont {
                                            font_size: FontSize::Px(15.0),
                                            ..default()
                                        },
                                        TextColor(Color::srgb(0.38, 0.88, 1.0)),
                                    ));
                                });

                            // Quick-add discovered files on disk
                            if !candidates.is_empty() {
                                box_ui.spawn((
                                    Text::new("Discovered on disk (click to add immediately):"),
                                    TextFont {
                                        font_size: FontSize::Px(12.0),
                                        ..default()
                                    },
                                    TextColor(TEXT_MUTED),
                                ));
                                for cand in candidates.into_iter().take(6) {
                                    let lbl = cand
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("file")
                                        .to_string();
                                    spawn_button(
                                        box_ui,
                                        &format!("+ {}", lbl),
                                        BG_CARD,
                                        UiAction::AddCandidate(cand),
                                        13.0,
                                    );
                                }
                            }

                            box_ui
                                .spawn(Node {
                                    column_gap: Val::Px(10.0),
                                    justify_content: JustifyContent::FlexEnd,
                                    ..default()
                                })
                                .with_children(|row| {
                                    spawn_button(row, "Cancel (ESC)", BTN_NEUTRAL, UiAction::CancelModal, 14.0);
                                    spawn_button(row, confirm_lbl, BTN_PRIMARY, UiAction::ConfirmModal, 14.0);
                                });
                        });
                });
            }
        });
}

fn spawn_playing_ui(commands: &mut Commands, launcher: &LauncherState, sim: &SimState) {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            UiRoot,
        ))
        .with_children(|root| {
            // Top-left live HUD
            root.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(12.0),
                    left: Val::Px(12.0),
                    padding: UiRect::all(Val::Px(10.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.05, 0.07, 0.12, 0.78)),
            ))
            .with_children(|hud| {
                hud.spawn((
                    Text::new("vsdbox loading..."),
                    TextFont {
                        font_size: FontSize::Px(15.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                    HudText,
                ));
            });

            // Top-right quick Back to Library button
            root.spawn(Node {
                position_type: PositionType::Absolute,
                top: Val::Px(12.0),
                right: Val::Px(12.0),
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|top_r| {
                spawn_button(top_r, "Library (ESC)", BTN_NEUTRAL, UiAction::BackToLibrary, 13.0);
            });

            // Minimal FPS Crosshair in center of screen
            if sim.is_fps && !launcher.paused {
                root.spawn(Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|ch| {
                    ch.spawn((
                        Text::new("+"),
                        TextFont {
                            font_size: FontSize::Px(22.0),
                            ..default()
                        },
                        TextColor(Color::srgba(0.25, 0.95, 0.65, 0.85)),
                    ));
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
                    BackgroundColor(Color::srgba(0.01, 0.02, 0.05, 0.72)),
                ))
                .with_children(|ov| {
                    ov.spawn((
                        Node {
                            width: Val::Px(340.0),
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(22.0)),
                            row_gap: Val::Px(10.0),
                            align_items: AlignItems::Stretch,
                            ..default()
                        },
                        BackgroundColor(BG_PANEL),
                    ))
                    .with_children(|menu| {
                        menu.spawn((
                            Text::new("PAUSED"),
                            TextFont {
                                font_size: FontSize::Px(22.0),
                                ..default()
                            },
                            TextColor(Color::WHITE),
                        ));
                        spawn_button(menu, "Resume (ESC)", BTN_PRIMARY, UiAction::ResumeGame, 15.0);
                        spawn_button(menu, "Restart (R)", BTN_ACCENT, UiAction::RestartGame, 15.0);
                        spawn_button(menu, "Switch Camera (C)", BTN_NEUTRAL, UiAction::SwitchCamera, 15.0);
                        spawn_button(menu, "Back to Library", BTN_WARN, UiAction::BackToLibrary, 15.0);
                        spawn_button(menu, "Quit", BTN_DANGER, UiAction::QuitApp, 15.0);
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
    mut fixed_time: ResMut<Time<Fixed>>,
    mut exit: MessageWriter<AppExit>,
) {
    let actions: Vec<UiAction> = pending.0.drain(..).collect();
    for action in actions {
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
            &mut fixed_time,
            &mut exit,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
    mut launcher: ResMut<LauncherState>,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut clear_color: ResMut<ClearColor>,
    mut fixed_time: ResMut<Time<Fixed>>,
    mut exit: MessageWriter<AppExit>,
) {
    match launcher.screen {
        AppScreen::Library => {
            if launcher.modal != ModalKind::None {
                if keys.just_pressed(KeyCode::Escape) {
                    execute_action(
                        UiAction::CancelModal,
                        &mut commands,
                        &mut launcher,
                        &mut sim,
                        &mut registry,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        &mut clear_color,
                        &mut fixed_time,
                        &mut exit,
                    );
                } else if keys.just_pressed(KeyCode::Enter) {
                    execute_action(
                        UiAction::ConfirmModal,
                        &mut commands,
                        &mut launcher,
                        &mut sim,
                        &mut registry,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        &mut clear_color,
                        &mut fixed_time,
                        &mut exit,
                    );
                }
                return;
            }

            let count = launcher.library.entries.len();
            if count > 0 {
                if keys.just_pressed(KeyCode::ArrowDown) {
                    let next = launcher.selected_idx.map(|i| (i + 1) % count).unwrap_or(0);
                    launcher.selected_idx = Some(next);
                    launcher.ui_dirty = true;
                }
                if keys.just_pressed(KeyCode::ArrowUp) {
                    let prev = launcher
                        .selected_idx
                        .map(|i| (i + count - 1) % count)
                        .unwrap_or(0);
                    launcher.selected_idx = Some(prev);
                    launcher.ui_dirty = true;
                }
                if keys.just_pressed(KeyCode::Enter) {
                    execute_action(
                        UiAction::PlaySelected,
                        &mut commands,
                        &mut launcher,
                        &mut sim,
                        &mut registry,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        &mut clear_color,
                        &mut fixed_time,
                        &mut exit,
                    );
                }
            }
            if keys.just_pressed(KeyCode::KeyA) {
                execute_action(
                    UiAction::OpenAddModal,
                    &mut commands,
                    &mut launcher,
                    &mut sim,
                    &mut registry,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                    &mut clear_color,
                    &mut fixed_time,
                    &mut exit,
                );
            }
            if keys.just_pressed(KeyCode::KeyN) {
                execute_action(
                    UiAction::OpenNewModModal,
                    &mut commands,
                    &mut launcher,
                    &mut sim,
                    &mut registry,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                    &mut clear_color,
                    &mut fixed_time,
                    &mut exit,
                );
            }
        }
        AppScreen::Playing => {
            if keys.just_pressed(KeyCode::Escape) {
                launcher.paused = !launcher.paused;
                launcher.ui_dirty = true;
            }
            if !launcher.paused {
                if keys.just_pressed(KeyCode::KeyC) {
                    execute_action(
                        UiAction::SwitchCamera,
                        &mut commands,
                        &mut launcher,
                        &mut sim,
                        &mut registry,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        &mut clear_color,
                        &mut fixed_time,
                        &mut exit,
                    );
                }
                if keys.just_pressed(KeyCode::KeyR) {
                    execute_action(
                        UiAction::RestartGame,
                        &mut commands,
                        &mut launcher,
                        &mut sim,
                        &mut registry,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        &mut clear_color,
                        &mut fixed_time,
                        &mut exit,
                    );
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
    fixed_time: &mut Time<Fixed>,
    exit: &mut MessageWriter<AppExit>,
) {
    match action {
        UiAction::SelectEntry(idx) => {
            launcher.selected_idx = Some(idx);
            launcher.ui_dirty = true;
        }
        UiAction::PlaySelected => {
            if let Some(entry) = launcher
                .selected_idx
                .and_then(|i| launcher.library.entries.get(i))
                .cloned()
            {
                launcher.active_file = Some(entry.path.clone());
                launcher.last_modified = std::fs::metadata(&entry.path).and_then(|m| m.modified()).ok();
                launcher.screen = AppScreen::Playing;
                launcher.paused = false;
                load_game_into_scene(
                    &entry.path,
                    commands,
                    sim,
                    registry,
                    meshes,
                    materials,
                    images,
                    clear_color,
                    fixed_time,
                );
                launcher.ui_dirty = true;
            }
        }
        UiAction::VerifySelected => {
            if let Some(idx) = launcher.selected_idx {
                match launcher.library.verify_entry(idx) {
                    Ok(summary) => launcher.status_toast = format!("Verified: {}", summary),
                    Err(e) => launcher.status_toast = format!("Verify error: {}", e),
                }
                launcher.ui_dirty = true;
            }
        }
        UiAction::PackSelected => {
            if let Some(idx) = launcher.selected_idx {
                match launcher.library.pack_entry(idx) {
                    Ok(out) => {
                        launcher.status_toast = format!("Packed & added: {}", out.display());
                    }
                    Err(e) => launcher.status_toast = format!("Pack error: {}", e),
                }
                launcher.ui_dirty = true;
            }
        }
        UiAction::RemoveSelected => {
            if let Some(idx) = launcher.selected_idx {
                if let Some(rem) = launcher.library.remove_entry(idx) {
                    launcher.status_toast = format!("Removed '{}' from library", rem.title);
                    if launcher.library.entries.is_empty() {
                        launcher.selected_idx = None;
                    } else {
                        launcher.selected_idx = Some(idx.min(launcher.library.entries.len() - 1));
                    }
                    launcher.ui_dirty = true;
                }
            }
        }
        UiAction::OpenAddModal => {
            launcher.modal = ModalKind::AddPath;
            launcher.input_buffer.clear();
            launcher.ui_dirty = true;
        }
        UiAction::OpenNewModModal => {
            launcher.modal = ModalKind::NewMod;
            launcher.input_buffer.clear();
            launcher.ui_dirty = true;
        }
        UiAction::ScanExamples => {
            let added = launcher.library.scan_directory(&PathBuf::from("examples"));
            let _ = launcher.library.save();
            if launcher.selected_idx.is_none() && !launcher.library.entries.is_empty() {
                launcher.selected_idx = Some(0);
            }
            launcher.status_toast = format!("Scanned examples/: {} new game(s) added", added);
            launcher.ui_dirty = true;
        }
        UiAction::AddCandidate(path) => {
            match launcher.library.add_path(&path) {
                Ok((_, idx)) => {
                    launcher.selected_idx = Some(idx);
                    launcher.modal = ModalKind::None;
                    launcher.status_toast = format!("Added '{}'", path.display());
                }
                Err(e) => launcher.status_toast = e,
            }
            launcher.ui_dirty = true;
        }
        UiAction::ConfirmModal => {
            let text = launcher.input_buffer.trim().to_string();
            match launcher.modal {
                ModalKind::AddPath => match launcher.library.add_path(&PathBuf::from(&text)) {
                    Ok((cnt, idx)) => {
                        launcher.selected_idx = Some(idx);
                        launcher.modal = ModalKind::None;
                        launcher.status_toast = if cnt > 1 {
                            format!("Added {} games/mods from '{}'", cnt, text)
                        } else {
                            format!("Added '{}'", text)
                        };
                    }
                    Err(e) => launcher.status_toast = e,
                },
                ModalKind::NewMod => match launcher.library.create_new_mod(&text) {
                    Ok(idx) => {
                        let p = launcher.library.entries[idx].path.display().to_string();
                        launcher.selected_idx = Some(idx);
                        launcher.modal = ModalKind::None;
                        launcher.status_toast = format!("Created & verified new mod: {}", p);
                    }
                    Err(e) => launcher.status_toast = e,
                },
                ModalKind::None => {}
            }
            launcher.ui_dirty = true;
        }
        UiAction::CancelModal => {
            launcher.modal = ModalKind::None;
            launcher.ui_dirty = true;
        }
        UiAction::ResumeGame => {
            launcher.paused = false;
            launcher.ui_dirty = true;
        }
        UiAction::RestartGame => {
            if let Some(file) = launcher.active_file.clone() {
                launcher.paused = false;
                load_game_into_scene(
                    &file,
                    commands,
                    sim,
                    registry,
                    meshes,
                    materials,
                    images,
                    clear_color,
                    fixed_time,
                );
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
    if let Ok(mtime) = std::fs::metadata(&file).and_then(|m| m.modified()) {
        if launcher.last_modified != Some(mtime) {
            launcher.last_modified = Some(mtime);
            load_game_into_scene(
                &file,
                &mut commands,
                &mut sim,
                &mut registry,
                &mut meshes,
                &mut materials,
                &mut images,
                &mut clear_color,
                &mut fixed_time,
            );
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
    mut transforms: Query<&mut Transform, With<SimVisualEntity>>,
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
    if keys.pressed(KeyCode::KeyD) {
        frame.move_x += 1.0;
    }
    if keys.pressed(KeyCode::KeyA) {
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
            sim.status_banner = format!("RUNTIME ERROR [{}]: {}", err.code, err.details);
            return;
        }
        session.snapshot()
    };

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

        if let Some(&bevy_ent) = registry.spawned.get(&ent.entity_id) {
            if let Ok(mut tf) = transforms.get_mut(bevy_ent) {
                tf.translation = pos;
                tf.rotation = rot;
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
                            SimVisualEntity,
                        ))
                        .id();
                    registry.spawned.insert(ent.entity_id, bevy_ent);
                } else if !subs.is_empty() {
                    let parent = commands
                        .spawn((
                            Transform::from_translation(pos).with_rotation(rot),
                            Visibility::default(),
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

fn update_camera(
    launcher: Res<LauncherState>,
    sim: Res<SimState>,
    mut cam_q: Query<&mut Transform, With<MainCamera>>,
) {
    if launcher.screen != AppScreen::Playing {
        return;
    }
    let Some(session) = sim.session.as_ref() else {
        return;
    };
    let Ok(mut cam_tf) = cam_q.single_mut() else {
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
                    let eye = pos + Vec3::new(0.0, pl.height * 0.35, 0.0);
                    let look_rot = Quat::from_euler(EulerRot::YXZ, sim.yaw, sim.pitch, 0.0);
                    *cam_tf = Transform::from_translation(eye).with_rotation(look_rot);
                    return;
                }
                PlayerMode::Tps => {
                    let offset = Vec3::new(0.0, 3.0, 6.5);
                    *cam_tf = Transform::from_translation(pos + offset)
                        .looking_at(pos + Vec3::Y, Vec3::Y);
                    return;
                }
                PlayerMode::Vehicle { .. } => {
                    let back = rot * Vec3::new(0.0, 3.2, 8.5);
                    *cam_tf = Transform::from_translation(pos + back)
                        .looking_at(pos + Vec3::Y * 0.8, Vec3::Y);
                    return;
                }
            }
        }
    }

    let named_idx = sim.camera_idx.saturating_sub(1);
    if let Some(cam_cfg) = game.cameras.get(named_idx).or_else(|| game.cameras.first()) {
        *cam_tf = Transform::from_xyz(cam_cfg.at.x, cam_cfg.at.y, cam_cfg.at.z)
            .looking_at(Vec3::new(cam_cfg.look.x, cam_cfg.look.y, cam_cfg.look.z), Vec3::Y);
    }
}

fn update_hud(
    launcher: Res<LauncherState>,
    sim: Res<SimState>,
    mut hud_q: Query<&mut Text, With<HudText>>,
) {
    if launcher.screen != AppScreen::Playing {
        return;
    }
    let Ok(mut text) = hud_q.single_mut() else {
        return;
    };
    let mut lines = vec![
        format!(
            "{} {}",
            sim.status_banner,
            if launcher.watch { "[WATCH]" } else { "" }
        ),
        "WASD move | Space jump | F/LClick fire | RClick aim | E use | Q alt | C cam | ESC menu"
            .to_string(),
    ];
    if let Some(session) = sim.session.as_ref() {
        let snap = session.snapshot();
        lines.push(format!("tick: {}", snap.tick));
        for (k, v) in snap.hud {
            let val_s = match v {
                TelemetryValue::I32(x) => x.to_string(),
                TelemetryValue::F32(x) => format!("{:.2}", x),
                TelemetryValue::Bool(b) => b.to_string(),
                TelemetryValue::Str(s) => s,
                TelemetryValue::Vec3(a) => format!("({:.1}, {:.1}, {:.1})", a[0], a[1], a[2]),
            };
            lines.push(format!("  {}: {}", k, val_s));
        }
    }
    text.0 = lines.join("\n");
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
        LinearRgba::rgb(1.8, 1.8, 1.8)
    } else {
        LinearRgba::rgb(
            m.color[0] * m.emissive * 2.4,
            m.color[1] * m.emissive * 2.4,
            m.color[2] * m.emissive * 2.4,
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
