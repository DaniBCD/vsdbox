use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use clap::Parser;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use vsdbox_abi::{InputFrame, TelemetryValue};
use vsdbox_dsl::ir::{CompiledGame, PlayerMode};
use vsdbox_geom::GeomMesh;
use vsdbox_sim::LiveSession;

#[derive(Parser)]
#[command(name = "vsdbox-client", version, about = "Native Desktop Bevy player for .vsd games")]
struct ClientArgs {
    /// Path to the .vsd source file
    file: PathBuf,
    /// Watch the .vsd file and hot-reload on save
    #[arg(long)]
    watch: bool,
}

#[derive(Resource)]
struct ClientConfig {
    file: PathBuf,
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
}

#[derive(Resource, Default)]
struct AssetRegistry {
    part_meshes: HashMap<String, (Handle<Mesh>, Handle<StandardMaterial>)>,
    player_mesh: Option<(Handle<Mesh>, Handle<StandardMaterial>)>,
    spawned: HashMap<u32, Entity>,
}

#[derive(Component)]
struct HudText;

#[derive(Component)]
struct SimVisualEntity;

#[derive(Component)]
struct MainCamera;

#[derive(Component)]
struct SunLight;

fn main() {
    let args = ClientArgs::parse();
    let last_modified = std::fs::metadata(&args.file).and_then(|m| m.modified()).ok();

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: format!("vsdbox — {}", args.file.display()),
                resolution: (1280u32, 720u32).into(),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(ClientConfig {
            file: args.file,
            watch: args.watch,
            last_modified,
            watch_timer: Timer::new(Duration::from_millis(250), TimerMode::Repeating),
        })
        .insert_resource(SimState {
            session: None,
            status_banner: "Loading...".to_string(),
            camera_idx: 0,
            yaw: 0.0,
            pitch: -0.15,
        })
        .init_resource::<AssetRegistry>()
        .add_systems(Startup, setup_scene)
        .add_systems(
            Update,
            (handle_utility_keys, poll_hot_reload, update_camera, update_hud),
        )
        .add_systems(FixedUpdate, step_simulation_and_sync)
        .run();
}

fn setup_scene(
    mut commands: Commands,
    cfg: Res<ClientConfig>,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut clear_color: ResMut<ClearColor>,
    mut fixed_time: ResMut<Time<Fixed>>,
) {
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

    // Minimal translucent HUD box in top-left corner
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(12.0),
                left: Val::Px(12.0),
                padding: UiRect::all(Val::Px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.07, 0.12, 0.78)),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("vsdbox starting..."),
                TextFont {
                    font_size: FontSize::Px(16.0),
                    ..default()
                },
                TextColor(Color::WHITE),
                HudText,
            ));
        });

    reload_game(
        &cfg.file,
        &mut commands,
        &mut sim,
        &mut registry,
        &mut meshes,
        &mut materials,
        &mut clear_color,
        &mut fixed_time,
    );
}

#[allow(clippy::too_many_arguments)]
fn reload_game(
    path: &PathBuf,
    commands: &mut Commands,
    sim: &mut SimState,
    registry: &mut AssetRegistry,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    clear_color: &mut ClearColor,
    fixed_time: &mut Time<Fixed>,
) {
    // Despawn previous visual entities
    for (_, ent) in registry.spawned.drain() {
        commands.entity(ent).despawn();
    }
    registry.part_meshes.clear();

    let fname = path.display().to_string();
    let is_pkg = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("vsdpkg"));

    let (game, pkg_badge) = if is_pkg {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                sim.session = None;
                sim.status_banner = format!("READ ERROR: {}", e);
                return;
            }
        };
        match vsdbox_dsl::pkg::unpack_vsdpkg(&bytes) {
            Ok((manifest, g, _glb)) => (g, format!("[vsdpkg {}]", manifest.verdict)),
            Err(e) => {
                sim.session = None;
                sim.status_banner = format!("PKG ERROR: {}", e);
                return;
            }
        }
    } else {
        let src = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                sim.session = None;
                sim.status_banner = format!("READ ERROR: {}", e);
                return;
            }
        };
        match vsdbox_dsl::compile_source(&src, Some(&fname)) {
            Ok(g) => (g, String::new()),
            Err(diags) => {
                sim.session = None;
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
            sim.session = None;
            sim.status_banner = format!("INIT ERROR [{}]: {}", e.code, e.details);
            return;
        }
    };

    // Match Bevy fixed timestep to world.tick_hz
    fixed_time.set_timestep_hz(game.world.tick_hz.max(1) as f64);

    // Apply sky color preset
    clear_color.0 = match game.world.sky.as_str() {
        "sunset" => Color::srgb(0.85, 0.45, 0.28),
        "night" => Color::srgb(0.04, 0.07, 0.14),
        "studio" => Color::srgb(0.28, 0.31, 0.36),
        _ => Color::srgb(0.45, 0.72, 0.95),
    };

    // Build GPU meshes & PBR materials for every `part`
    for (name, gm) in &game.parts {
        let bevy_mesh = geom_mesh_to_bevy(gm);
        let mesh_h = meshes.add(bevy_mesh);
        let m = &gm.material;
        let alpha_mode = if m.opacity < 0.99 {
            AlphaMode::Blend
        } else {
            AlphaMode::Opaque
        };
        let mat_h = materials.add(StandardMaterial {
            base_color: Color::srgba(m.color[0], m.color[1], m.color[2], m.opacity),
            metallic: m.metallic,
            perceptual_roughness: m.roughness.clamp(0.08, 1.0),
            emissive: LinearRgba::rgb(
                m.color[0] * m.emissive * 2.0,
                m.color[1] * m.emissive * 2.0,
                m.color[2] * m.emissive * 2.0,
            ),
            alpha_mode,
            ..default()
        });
        registry.part_meshes.insert(name.clone(), (mesh_h, mat_h));
    }

    // Optional player proxy mesh for third-person / overview views
    if let Some(pl) = &game.player {
        let pm = GeomMesh::make_cylinder(pl.radius, pl.height, 16);
        let mesh_h = meshes.add(geom_mesh_to_bevy(&pm));
        let mat_h = materials.add(StandardMaterial {
            base_color: Color::srgb(0.18, 0.82, 0.78),
            perceptual_roughness: 0.45,
            ..default()
        });
        registry.player_mesh = Some((mesh_h, mat_h));
    }

    sim.status_banner = format!(
        "OK — {} ({} Hz) {}",
        game.world.title, game.world.tick_hz, pkg_badge
    );
    sim.session = Some(session);
}

fn geom_mesh_to_bevy(gm: &GeomMesh) -> Mesh {
    // Expand per-triangle vertices with flat face normals for crisp architectural/faceted shading
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(gm.triangles.len() * 3);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(gm.triangles.len() * 3);
    let mut indices: Vec<u32> = Vec::with_capacity(gm.triangles.len() * 3);

    for &[i0, i1, i2] in &gm.triangles {
        let p0 = Vec3::from_array(gm.positions[i0 as usize]);
        let p1 = Vec3::from_array(gm.positions[i1 as usize]);
        let p2 = Vec3::from_array(gm.positions[i2 as usize]);
        let n = (p1 - p0).cross(p2 - p0).normalize_or_zero().to_array();
        let base = positions.len() as u32;
        positions.push(p0.to_array());
        positions.push(p1.to_array());
        positions.push(p2.to_array());
        normals.push(n);
        normals.push(n);
        normals.push(n);
        indices.push(base);
        indices.push(base + 1);
        indices.push(base + 2);
    }

    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

fn handle_utility_keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
    cfg: Res<ClientConfig>,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut clear_color: ResMut<ClearColor>,
    mut fixed_time: ResMut<Time<Fixed>>,
) {
    if keys.just_pressed(KeyCode::KeyC) {
        let cam_count = sim
            .session
            .as_ref()
            .map(|s| s.game().cameras.len() + 1)
            .unwrap_or(1);
        sim.camera_idx = (sim.camera_idx + 1) % cam_count.max(1);
    }
    if keys.just_pressed(KeyCode::KeyR) {
        reload_game(
            &cfg.file,
            &mut commands,
            &mut sim,
            &mut registry,
            &mut meshes,
            &mut materials,
            &mut clear_color,
            &mut fixed_time,
        );
    }
    // Keyboard yaw turning with Left/Right arrows when not using WASD
    if keys.pressed(KeyCode::ArrowLeft) {
        sim.yaw += 0.04;
    }
    if keys.pressed(KeyCode::ArrowRight) {
        sim.yaw -= 0.04;
    }
}

#[allow(clippy::too_many_arguments)]
fn poll_hot_reload(
    time: Res<Time>,
    mut cfg: ResMut<ClientConfig>,
    mut commands: Commands,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut clear_color: ResMut<ClearColor>,
    mut fixed_time: ResMut<Time<Fixed>>,
) {
    if !cfg.watch {
        return;
    }
    if !cfg.watch_timer.tick(time.delta()).just_finished() {
        return;
    }
    if let Ok(mtime) = std::fs::metadata(&cfg.file).and_then(|m| m.modified()) {
        if cfg.last_modified != Some(mtime) {
            cfg.last_modified = Some(mtime);
            let file = cfg.file.clone();
            reload_game(
                &file,
                &mut commands,
                &mut sim,
                &mut registry,
                &mut meshes,
                &mut materials,
                &mut clear_color,
                &mut fixed_time,
            );
        }
    }
}

fn step_simulation_and_sync(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut transforms: Query<&mut Transform, With<SimVisualEntity>>,
) {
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
            if let Some((mesh_h, mat_h)) = visual {
                let bevy_ent = commands
                    .spawn((
                        Mesh3d(mesh_h),
                        MeshMaterial3d(mat_h),
                        Transform::from_translation(pos).with_rotation(rot),
                        SimVisualEntity,
                    ))
                    .id();
                registry.spawned.insert(ent.entity_id, bevy_ent);
            }
        }
    }

    // Despawn visuals for entities removed from simulation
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
    sim: Res<SimState>,
    mut cam_q: Query<&mut Transform, With<MainCamera>>,
) {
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
                    *cam_tf = Transform::from_translation(pos + offset).looking_at(pos + Vec3::Y, Vec3::Y);
                    return;
                }
                PlayerMode::Vehicle { .. } => {
                    let back = rot * Vec3::new(0.0, 3.2, 8.5);
                    *cam_tf = Transform::from_translation(pos + back).looking_at(pos + Vec3::Y * 0.8, Vec3::Y);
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
    sim: Res<SimState>,
    cfg: Res<ClientConfig>,
    mut hud_q: Query<&mut Text, With<HudText>>,
) {
    let Ok(mut text) = hud_q.single_mut() else {
        return;
    };
    let mut lines = vec![
        format!("vsdbox | {} {}", sim.status_banner, if cfg.watch { "[WATCH]" } else { "" }),
        "Controls: WASD move | Space jump | E use | F/Click fire | C cam | R reset".to_string(),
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
