use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use clap::Parser;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use vsdbox_abi::{InputFrame, TelemetryValue};
use vsdbox_dsl::ir::{CompiledGame, PlayerMode};
use vsdbox_geom::{GeomMesh, Material, SurfacePattern};
use vsdbox_sim::LiveSession;

#[derive(Parser)]
#[command(name = "vsdbox-client", version, about = "Native Desktop Bevy player for .vsd games")]
struct ClientArgs {
    /// Path to the .vsd or .vsdpkg source file
    file: PathBuf,
    /// Watch the file and hot-reload on save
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
    /// Each `part` can contain multiple material sub-meshes.
    part_meshes: HashMap<String, Vec<(Handle<Mesh>, Handle<StandardMaterial>)>>,
    player_mesh: Option<Vec<(Handle<Mesh>, Handle<StandardMaterial>)>>,
    spawned: HashMap<u32, Entity>,
    spawned_lights: Vec<Entity>,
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

#[allow(clippy::too_many_arguments)]
fn setup_scene(
    mut commands: Commands,
    cfg: Res<ClientConfig>,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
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
        &mut images,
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
    images: &mut Assets<Image>,
    clear_color: &mut ClearColor,
    fixed_time: &mut Time<Fixed>,
) {
    // Despawn previous visual entities and point lights
    for (_, ent) in registry.spawned.drain() {
        commands.entity(ent).despawn();
    }
    for l_ent in registry.spawned_lights.drain(..) {
        commands.entity(l_ent).despawn();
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
        "night" => Color::srgb(0.025, 0.035, 0.085),
        "studio" => Color::srgb(0.28, 0.31, 0.36),
        _ => Color::srgb(0.45, 0.72, 0.95),
    };

    // Build GPU multi-material sub-meshes & procedural PBR materials for every `part`
    for (name, gm) in &game.parts {
        let subs = build_part_submeshes(gm, meshes, materials, images);
        registry.part_meshes.insert(name.clone(), subs);
    }

    // Spawn scene point lights from `light { ... }` blocks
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

    // Optional fallback player proxy mesh (when `player` has no custom `mesh:`)
    if let Some(pl) = &game.player {
        let mut pm = GeomMesh::make_cylinder(pl.radius, pl.height, 16);
        pm.apply_material(Material {
            color: [0.18, 0.82, 0.78],
            roughness: 0.45,
            ..Default::default()
        });
        registry.player_mesh = Some(build_part_submeshes(&pm, meshes, materials, images));
    }

    sim.status_banner = format!(
        "OK — {} ({} Hz) {}",
        game.world.title, game.world.tick_hz, pkg_badge
    );
    sim.session = Some(session);
}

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

        // Box-projected triplanar UVs so procedural textures tile seamlessly without distortion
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

/// Bake deterministic tileable 256x256 procedural textures matching `vsdbox-render`.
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
                        r = 1.0;
                        g = 1.0;
                        b = 1.0;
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

#[allow(clippy::too_many_arguments)]
fn handle_utility_keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
    cfg: Res<ClientConfig>,
    mut sim: ResMut<SimState>,
    mut registry: ResMut<AssetRegistry>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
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
            &mut images,
            &mut clear_color,
            &mut fixed_time,
        );
    }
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
    mut images: ResMut<Assets<Image>>,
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
                &mut images,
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
