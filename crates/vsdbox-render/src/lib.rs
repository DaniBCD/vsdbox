pub mod gif;
pub mod hud;

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use vsdbox_dsl::ir::{CameraConfig, CompiledGame, VisualAnim, WorldSpace};
use vsdbox_geom::{GeomMesh, Material, SurfacePattern};
use vsdbox_sim::SceneSnapshot;

#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    pub width: u32,
    pub height: u32,
    pub show_hud: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            width: 800,
            height: 450,
            show_hud: true,
        }
    }
}

#[derive(Clone, Copy)]
struct V3(f32, f32, f32);

impl V3 {
    #[inline]
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self(self.0 - o.0, self.1 - o.1, self.2 - o.2)
    }
    #[inline]
    fn mul(self, s: f32) -> Self {
        Self(self.0 * s, self.1 * s, self.2 * s)
    }
    #[inline]
    fn dot(self, o: Self) -> f32 {
        self.0 * o.0 + self.1 * o.1 + self.2 * o.2
    }
    #[inline]
    fn cross(self, o: Self) -> Self {
        Self(
            self.1 * o.2 - self.2 * o.1,
            self.2 * o.0 - self.0 * o.2,
            self.0 * o.1 - self.1 * o.0,
        )
    }
    #[inline]
    fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    #[inline]
    fn norm(self) -> Self {
        let l = self.len();
        if l > 1e-6 {
            self.mul(1.0 / l)
        } else {
            Self(0.0, 1.0, 0.0)
        }
    }
}

#[derive(Clone, Copy)]
struct PointLight {
    pos: V3,
    color: [f32; 3], // linear RGB * intensity
    radius: f32,
    inv_radius_sq: f32,
}

/// Rotate vector `v` by unit quaternion `q = [x, y, z, w]`.
#[inline]
fn quat_rotate(q: [f32; 4], v: V3) -> V3 {
    let u = V3(q[0], q[1], q[2]);
    let s = q[3];
    let uv = u.cross(v);
    let uuv = u.cross(uv);
    v.add(uv.mul(2.0 * s)).add(uuv.mul(2.0))
}

struct CameraBasis {
    eye: V3,
    right: V3,
    up: V3,
    forward: V3,
    tan_half_fov: f32,
    aspect: f32,
    ortho_half_h: Option<f32>,
}

impl CameraBasis {
    fn from_config(cam: &CameraConfig, width: u32, height: u32) -> Self {
        let eye = V3(cam.at.x, cam.at.y, cam.at.z);
        let target = V3(cam.look.x, cam.look.y, cam.look.z);
        let forward = target.sub(eye).norm();
        let world_up = if forward.1.abs() > 0.98 {
            V3(0.0, 0.0, -1.0)
        } else {
            V3(0.0, 1.0, 0.0)
        };
        let right = forward.cross(world_up).norm();
        let up = right.cross(forward).norm();
        let tan_half_fov = (cam.fov.clamp(15.0, 120.0).to_radians() * 0.5).tan();
        let aspect = (width as f32) / (height.max(1) as f32);
        let ortho_half_h = cam.ortho.map(|oh| (oh * 0.5).max(0.05));
        Self {
            eye,
            right,
            up,
            forward,
            tan_half_fov,
            aspect,
            ortho_half_h,
        }
    }

    #[inline]
    fn world_to_cam(&self, p: V3) -> V3 {
        let rel = p.sub(self.eye);
        V3(rel.dot(self.right), rel.dot(self.up), rel.dot(self.forward))
    }

    #[inline]
    fn project(&self, cam_p: V3, w: f32, h: f32) -> (f32, f32, f32) {
        let z = cam_p.2.max(0.05);
        let (ndc_x, ndc_y) = if let Some(half_h) = self.ortho_half_h {
            (cam_p.0 / (half_h * self.aspect), cam_p.1 / half_h)
        } else {
            (
                cam_p.0 / (z * self.tan_half_fov * self.aspect),
                cam_p.1 / (z * self.tan_half_fov),
            )
        };
        let sx = (ndc_x * 0.5 + 0.5) * w;
        let sy = (0.5 - ndc_y * 0.5) * h;
        (sx, sy, z)
    }
}

struct SkyColors {
    zenith: [f32; 3],
    horizon: [f32; 3],
    ground: [f32; 3],
    fog_color: [f32; 3],
    fog_density: f32,
    sun_dir: V3,
    sun_color: [f32; 3],
    ambient_sky: [f32; 3],
    ambient_ground: [f32; 3],
    has_stars: bool,
    sun_glow_strength: f32,
}

fn sky_preset(name: &str) -> SkyColors {
    match name {
        "flat" => SkyColors {
            zenith: [0.048, 0.072, 0.132],
            horizon: [0.088, 0.125, 0.210],
            ground: [0.036, 0.054, 0.098],
            fog_color: [0.068, 0.098, 0.170],
            fog_density: 0.0,
            sun_dir: V3(0.22, 0.42, 0.88).norm(),
            sun_color: [0.95, 0.96, 1.0],
            ambient_sky: [0.58, 0.62, 0.68],
            ambient_ground: [0.46, 0.49, 0.55],
            has_stars: false,
            sun_glow_strength: 0.0,
        },
        "sunset" => SkyColors {
            zenith: [0.10, 0.14, 0.36],
            horizon: [0.98, 0.42, 0.22],
            ground: [0.14, 0.10, 0.12],
            fog_color: [0.65, 0.32, 0.24],
            fog_density: 0.0042,
            sun_dir: V3(0.60, 0.34, 0.72).norm(),
            sun_color: [1.35, 0.78, 0.42],
            ambient_sky: [0.42, 0.26, 0.32],
            ambient_ground: [0.14, 0.10, 0.12],
            has_stars: false,
            sun_glow_strength: 1.4,
        },
        "night" => SkyColors {
            zenith: [0.008, 0.012, 0.036],
            horizon: [0.075, 0.045, 0.145],
            ground: [0.012, 0.015, 0.030],
            fog_color: [0.038, 0.032, 0.088],
            fog_density: 0.0058,
            sun_dir: V3(-0.38, 0.78, 0.49).norm(),
            sun_color: [0.42, 0.56, 0.92],
            ambient_sky: [0.10, 0.14, 0.28],
            ambient_ground: [0.035, 0.045, 0.075],
            has_stars: true,
            sun_glow_strength: 0.35,
        },
        "studio" => SkyColors {
            zenith: [0.18, 0.22, 0.28],
            horizon: [0.34, 0.38, 0.44],
            ground: [0.15, 0.17, 0.20],
            fog_color: [0.28, 0.31, 0.36],
            fog_density: 0.0022,
            sun_dir: V3(0.45, 0.82, 0.35).norm(),
            sun_color: [1.15, 1.12, 1.08],
            ambient_sky: [0.40, 0.43, 0.48],
            ambient_ground: [0.20, 0.22, 0.25],
            has_stars: false,
            sun_glow_strength: 0.3,
        },
        _ => SkyColors {
            // "day"
            zenith: [0.16, 0.44, 0.88],
            horizon: [0.68, 0.84, 0.98],
            ground: [0.22, 0.28, 0.30],
            fog_color: [0.58, 0.74, 0.90],
            fog_density: 0.0025,
            sun_dir: V3(0.50, 0.78, 0.38).norm(),
            sun_color: [1.22, 1.14, 1.02],
            ambient_sky: [0.34, 0.46, 0.62],
            ambient_ground: [0.20, 0.20, 0.18],
            has_stars: false,
            sun_glow_strength: 0.9,
        },
    }
}

/// Orthographic directional shadow map (`SHADOW_RES x SHADOW_RES`) with 2x2 PCF filtering.
const SHADOW_RES: usize = 512;

struct ShadowMap {
    center: V3,
    right: V3,
    up: V3,
    light_dir: V3,
    half_extent: f32,
    depth: Vec<f32>,
}

impl ShadowMap {
    fn new(center: V3, sun_dir: V3, half_extent: f32) -> Self {
        let light_dir = sun_dir.norm();
        let ref_up = if light_dir.1.abs() > 0.95 {
            V3(0.0, 0.0, 1.0)
        } else {
            V3(0.0, 1.0, 0.0)
        };
        let right = ref_up.cross(light_dir).norm();
        let up = light_dir.cross(right).norm();
        Self {
            center,
            right,
            up,
            light_dir,
            half_extent,
            depth: vec![f32::INFINITY; SHADOW_RES * SHADOW_RES],
        }
    }

    #[inline]
    fn project(&self, wp: V3) -> (f32, f32, f32) {
        let rel = wp.sub(self.center);
        let lx = rel.dot(self.right) / self.half_extent;
        let ly = rel.dot(self.up) / self.half_extent;
        // Smaller lz = closer to sun along +light_dir
        let lz = -rel.dot(self.light_dir);
        let sx = (lx * 0.5 + 0.5) * (SHADOW_RES as f32);
        let sy = (0.5 - ly * 0.5) * (SHADOW_RES as f32);
        (sx, sy, lz)
    }

    fn rasterize_mesh(&mut self, mesh: &GeomMesh, pos: V3, rot: [f32; 4], scale: f32) {
        for (ti, &[i0, i1, i2]) in mesh.triangles.iter().enumerate() {
            let m = mesh.tri_material(ti);
            if m.opacity < 0.85 {
                continue;
            }
            let p0 = quat_rotate(rot, arr_to_v3(mesh.positions[i0 as usize]).mul(scale)).add(pos);
            let p1 = quat_rotate(rot, arr_to_v3(mesh.positions[i1 as usize]).mul(scale)).add(pos);
            let p2 = quat_rotate(rot, arr_to_v3(mesh.positions[i2 as usize]).mul(scale)).add(pos);
            let s0 = self.project(p0);
            let s1 = self.project(p1);
            let s2 = self.project(p2);

            let min_x = s0.0.min(s1.0).min(s2.0).floor().max(0.0) as usize;
            let max_x = s0.0.max(s1.0).max(s2.0).ceil().min((SHADOW_RES - 1) as f32) as usize;
            let min_y = s0.1.min(s1.1).min(s2.1).floor().max(0.0) as usize;
            let max_y = s0.1.max(s1.1).max(s2.1).ceil().min((SHADOW_RES - 1) as f32) as usize;
            if min_x > max_x || min_y > max_y {
                continue;
            }
            let area = edge_fn(s0.0, s0.1, s1.0, s1.1, s2.0, s2.1);
            if area.abs() < 1e-4 {
                continue;
            }
            let inv_area = 1.0 / area;
            for y in min_y..=max_y {
                let py = y as f32 + 0.5;
                let row = y * SHADOW_RES;
                for x in min_x..=max_x {
                    let px = x as f32 + 0.5;
                    let w0 = edge_fn(s1.0, s1.1, s2.0, s2.1, px, py) * inv_area;
                    let w1 = edge_fn(s2.0, s2.1, s0.0, s0.1, px, py) * inv_area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let z = w0 * s0.2 + w1 * s1.2 + w2 * s2.2;
                    let idx = row + x;
                    if z < self.depth[idx] {
                        self.depth[idx] = z;
                    }
                }
            }
        }
    }

    /// 2x2 PCF shadow factor in `[0.0 = shadowed .. 1.0 = lit]` with normal-offset bias.
    #[inline]
    fn sample_pcf(&self, wp: V3, normal: V3, ndotl: f32) -> f32 {
        let texel_world = (2.0 * self.half_extent) / (SHADOW_RES as f32);
        let biased_wp = wp.add(normal.mul(texel_world * 1.4));
        let (sx, sy, lz) = self.project(biased_wp);
        if sx < 1.0 || sy < 1.0 || sx >= (SHADOW_RES - 2) as f32 || sy >= (SHADOW_RES - 2) as f32 {
            return 1.0;
        }
        let bias = texel_world * (0.9 + 1.4 * (1.0 - ndotl).max(0.0));
        let ix = sx.floor() as usize;
        let iy = sy.floor() as usize;
        let fx = sx - ix as f32;
        let fy = sy - iy as f32;

        let s00 = if lz - bias <= self.depth[iy * SHADOW_RES + ix] { 1.0 } else { 0.0 };
        let s10 = if lz - bias <= self.depth[iy * SHADOW_RES + ix + 1] { 1.0 } else { 0.0 };
        let s01 = if lz - bias <= self.depth[(iy + 1) * SHADOW_RES + ix] { 1.0 } else { 0.0 };
        let s11 = if lz - bias <= self.depth[(iy + 1) * SHADOW_RES + ix + 1] { 1.0 } else { 0.0 };

        let top = s00 + (s10 - s00) * fx;
        let bot = s01 + (s11 - s01) * fx;
        top + (bot - top) * fy
    }
}

/// Resolve a named camera from the compiled game, or construct a sensible fallback overview camera.
pub fn resolve_camera(game: &CompiledGame, cam_name: Option<&str>) -> CameraConfig {
    if let Some(name) = cam_name {
        if let Some(c) = game.cameras.iter().find(|c| c.name == name) {
            return c.clone();
        }
    }
    if let Some(first) = game.cameras.first() {
        return first.clone();
    }
    if game.world.space == WorldSpace::TwoD {
        return CameraConfig {
            name: "default_2d".to_string(),
            at: vsdbox_abi::Vec3::new(0.0, 1.5, 20.0),
            look: vsdbox_abi::Vec3::new(0.0, 1.5, 0.0),
            fov: 55.0,
            ortho: Some(12.0),
            follow: game.player.as_ref().map(|p| p.entity_id),
            offset: None,
            smooth: None,
        };
    }
    CameraConfig {
        name: "default".to_string(),
        at: vsdbox_abi::Vec3::new(18.0, 14.0, 18.0),
        look: vsdbox_abi::Vec3::new(0.0, 1.0, 0.0),
        fov: 55.0,
        ortho: None,
        follow: None,
        offset: None,
        smooth: None,
    }
}

/// Apply optional `follow: <entity>` tracking offset from a `SceneSnapshot` to a `CameraConfig`.
pub fn apply_camera_follow(cam_cfg: &CameraConfig, snapshot: &SceneSnapshot) -> CameraConfig {
    let mut resolved = cam_cfg.clone();
    if let Some(eid) = cam_cfg.follow {
        if let Some(ent) = snapshot.entities.iter().find(|e| e.entity_id == eid) {
            if let Some(off) = cam_cfg.offset {
                resolved.at = vsdbox_abi::Vec3::new(
                    ent.position[0] + off.x,
                    ent.position[1] + off.y,
                    ent.position[2] + off.z,
                );
                resolved.look = vsdbox_abi::Vec3::new(
                    ent.position[0],
                    ent.position[1] + 0.9,
                    ent.position[2],
                );
            } else {
                resolved.at = vsdbox_abi::Vec3::new(
                    ent.position[0] + cam_cfg.at.x,
                    ent.position[1] + cam_cfg.at.y,
                    ent.position[2] + cam_cfg.at.z,
                );
                resolved.look = vsdbox_abi::Vec3::new(
                    ent.position[0] + cam_cfg.look.x,
                    ent.position[1] + cam_cfg.look.y,
                    ent.position[2] + cam_cfg.look.z,
                );
            }
        }
    }
    resolved
}

/// Render a `SceneSnapshot` to an RGBA8 framebuffer (zero GPU dependencies, deterministic CPU PBR rasterizer
/// with multi-material, directional shadow map, point lights, procedural triplanar PBR textures, and bloom).
pub fn render_snapshot_rgba(
    game: &CompiledGame,
    snapshot: &SceneSnapshot,
    cam_cfg: &CameraConfig,
    opts: RenderOptions,
) -> Vec<u8> {
    let w = opts.width.max(16) as usize;
    let h = opts.height.max(16) as usize;
    let mut color_buf = vec![[0.0f32; 3]; w * h];
    let mut depth_buf = vec![f32::INFINITY; w * h];

    let active_cam = apply_camera_follow(cam_cfg, snapshot);
    let cam = CameraBasis::from_config(&active_cam, opts.width, opts.height);
    let sky = sky_preset(&snapshot.sky);

    // 1. Fill rich procedural sky gradient + solar disc + optional starfield
    for y in 0..h {
        let ndc_y = 1.0 - 2.0 * ((y as f32 + 0.5) / h as f32);
        let row = y * w;
        for x in 0..w {
            let ndc_x = 2.0 * ((x as f32 + 0.5) / w as f32) - 1.0;
            let (ray, ray_y) = if cam.ortho_half_h.is_some() {
                (cam.forward, ndc_y * 0.6)
            } else {
                let r = cam
                    .forward
                    .add(cam.right.mul(ndc_x * cam.tan_half_fov * cam.aspect))
                    .add(cam.up.mul(ndc_y * cam.tan_half_fov))
                    .norm();
                (r, r.1.clamp(-1.0, 1.0))
            };
            let mut col = if ray_y >= 0.0 {
                let t = ray_y.powf(0.52);
                lerp3(sky.horizon, sky.zenith, t)
            } else {
                let t = (-ray_y).powf(0.45);
                lerp3(sky.horizon, sky.ground, t)
            };

            // Sun/Moon atmospheric glow disc
            let sun_align = ray.dot(sky.sun_dir).max(0.0);
            if sun_align > 0.7 && sky.sun_glow_strength > 0.0 {
                let halo = sun_align.powf(18.0) * 0.25 * sky.sun_glow_strength;
                let disc = sun_align.powf(420.0) * 1.8 * sky.sun_glow_strength;
                for ch in 0..3 {
                    col[ch] += sky.sun_color[ch] * (halo + disc);
                }
            }

            // Crisp deterministic starfield in night skies
            if sky.has_stars && ray_y > 0.08 {
                let sx = (ray.0 * 320.0).floor() as i32;
                let sy = (ray.1 * 320.0).floor() as i32;
                let sz = (ray.2 * 320.0).floor() as i32;
                let hval = hash3i(sx, sy, sz);
                if hval > 0.9965 {
                    let bright = ((hval - 0.9965) / 0.0035) * ray_y.min(0.6) * 1.8;
                    col[0] += bright * 0.85;
                    col[1] += bright * 0.92;
                    col[2] += bright * 1.10;
                }
            }

            color_buf[row + x] = col;
        }
    }

    // Optional fallback player proxy mesh (used only if player has no custom `mesh:`)
    let fallback_player_mesh = game.player.as_ref().map(|pl| {
        let mut m = GeomMesh::make_cylinder(pl.radius, pl.height, 14);
        m.apply_material(Material {
            color: [0.18, 0.82, 0.78],
            metallic: 0.2,
            roughness: 0.4,
            emissive: 0.15,
            opacity: 1.0,
            clearcoat: 0.25,
            pattern: SurfacePattern::Solid,
            pattern_scale: 1.0,
            texture_id: None,
        });
        m
    });

    // Precompute area-weighted auto-smooth vertex normals per part and per articulated rig limb
    let mut part_normals: std::collections::HashMap<&str, Vec<[f32; 3]>> =
        std::collections::HashMap::with_capacity(game.parts.len());
    for (name, mesh) in &game.parts {
        part_normals.insert(name.as_str(), mesh.compute_vertex_normals());
    }
    let mut rig_limb_normals: std::collections::HashMap<&str, Vec<Vec<[f32; 3]>>> =
        std::collections::HashMap::with_capacity(game.rigs.len());
    for (rname, rig) in &game.rigs {
        let norms: Vec<Vec<[f32; 3]>> = rig
            .limbs
            .iter()
            .map(|l| l.mesh.compute_vertex_normals())
            .collect();
        rig_limb_normals.insert(rname.as_str(), norms);
    }
    let fallback_player_normals = fallback_player_mesh
        .as_ref()
        .map(|m| m.compute_vertex_normals());

    // 2. Collect point lights (explicit `light` blocks + auto-harvested bright emissive entities + VFX flashes)
    let mut point_lights: Vec<PointLight> =
        Vec::with_capacity(game.lights.len() + 10 + snapshot.vfx.len());
    for l in &game.lights {
        let lin = [
            l.color[0].clamp(0.0, 1.0).powf(2.2) * l.intensity,
            l.color[1].clamp(0.0, 1.0).powf(2.2) * l.intensity,
            l.color[2].clamp(0.0, 1.0).powf(2.2) * l.intensity,
        ];
        point_lights.push(PointLight {
            pos: V3(l.at.x, l.at.y, l.at.z),
            color: lin,
            radius: l.radius,
            inv_radius_sq: 1.0 / (l.radius * l.radius).max(0.25),
        });
    }
    // Dynamic transient point lights from active explosions/sparks/hits
    for ev in &snapshot.vfx {
        if matches!(ev.kind.as_str(), "explosion" | "sparks" | "hit") {
            let fade = (1.0 - ev.age_secs / 0.55).clamp(0.0, 1.0);
            if fade <= 0.02 {
                continue;
            }
            let strength = if ev.kind == "explosion" { 16.0 } else { 7.0 } * fade * fade * ev.scale.clamp(0.3, 4.0);
            let radius = (8.0 + ev.scale * 6.0).clamp(6.0, 28.0);
            point_lights.push(PointLight {
                pos: V3(ev.position[0], ev.position[1], ev.position[2]),
                color: [
                    ev.color[0].clamp(0.0, 1.0).powf(2.2) * strength,
                    ev.color[1].clamp(0.0, 1.0).powf(2.2) * strength,
                    ev.color[2].clamp(0.0, 1.0).powf(2.2) * strength,
                ],
                radius,
                inv_radius_sq: 1.0 / (radius * radius),
            });
        }
    }
    // Auto-extract compact dynamic emissive lights (cores, plasma bolts, drones) so they light nearby wet surfaces
    let mut auto_lights = 0usize;
    for ent in &snapshot.entities {
        if auto_lights >= 10 {
            break;
        }
        if ent.rig_name.is_some() {
            continue;
        }
        let Some(ref pname) = ent.part_name else { continue };
        let Some(mesh) = game.parts.get(pname) else { continue };
        let bb = mesh.aabb();
        let he = bb.half_extents();
        let max_dim = he[0].max(he[1]).max(he[2]);
        // Only compact localized emissive objects (skip huge skyline/highway arrays)
        if max_dim > 4.5 {
            continue;
        }
        if let Some(em_mat) = mesh.material_palette().iter().find(|m| m.emissive >= 0.7) {
            let c = bb.center();
            let wp = quat_rotate(ent.rotation, V3(c[0], c[1], c[2]))
                .add(V3(ent.position[0], ent.position[1], ent.position[2]));
            let dist_to_cam = wp.sub(cam.eye).len();
            if dist_to_cam > 95.0 {
                continue;
            }
            let strength = em_mat.emissive * 5.5;
            let radius = 14.0;
            point_lights.push(PointLight {
                pos: wp,
                color: [
                    em_mat.color[0].powf(2.2) * strength,
                    em_mat.color[1].powf(2.2) * strength,
                    em_mat.color[2].powf(2.2) * strength,
                ],
                radius,
                inv_radius_sq: 1.0 / (radius * radius),
            });
            auto_lights += 1;
        }
    }

    // Precompute prefab visual animations (`spin`, `bob`, `spin_bob`, `pulse`)
    let prefab_anims: std::collections::HashMap<u32, VisualAnim> = game
        .prefabs
        .iter()
        .filter(|p| p.anim != VisualAnim::None)
        .map(|p| (p.id, p.anim))
        .collect();
    let t_secs = snapshot.tick as f32 / (game.world.tick_hz.max(1) as f32);

    // Posed meshes and base rotation for skeletal `.glb` entities.
    let skinned: std::collections::HashMap<u32, (vsdbox_geom::GeomMesh, Vec<[f32; 3]>, [f32; 4])> = snapshot
        .entities
        .iter()
        .filter(|e| e.rig_name.is_none())
        .filter_map(|e| {
            let mesh = game.parts.get(e.part_name.as_ref()?)?;
            let skin = mesh.skin.as_ref()?;
            let action = e.active_anim.as_ref().map(|(k, a)| (k.as_str(), *a));
            let speed = e.velocity[0].hypot(e.velocity[2]);
            let (positions, normals) = skin.skin(skin.select_clip(action, speed, t_secs));
            let mut posed = mesh.clone();
            posed.skin = None;
            posed.positions = positions;
            if !posed.normals.is_empty() {
                posed.normals = normals;
            }
            let vnorms = posed.compute_vertex_normals();
            // glTF characters face +Z, hence the half turn over the movement yaw.
            let rot = match e.facing_yaw {
                Some(yaw) => {
                    let half = (yaw + std::f32::consts::PI) * 0.5;
                    [0.0, half.sin(), 0.0, half.cos()]
                }
                None => e.rotation,
            };
            Some((e.entity_id, (posed, vnorms, rot)))
        })
        .collect();

    // 3. Build directional shadow map centered near camera focus
    let focus = cam.eye.add(cam.forward.mul(22.0));
    let mut shadow_map = ShadowMap::new(focus, sky.sun_dir, 48.0);
    for ent in &snapshot.entities {
        if ent.is_trigger {
            continue;
        }
        if let Some(ref rname) = ent.rig_name {
            if let Some(rig) = game.rigs.get(rname) {
                let (root_pos, root_rot, pose) = eval_entity_rig_state(ent, rig, t_secs);
                for limb in &rig.limbs {
                    let (lpos, lrot) = rig_limb_world_transform(root_pos, root_rot, limb, &pose);
                    shadow_map.rasterize_mesh(&limb.mesh, lpos, lrot, 1.0);
                }
                continue;
            }
        }
        let mesh_opt = match &ent.part_name {
            Some(name) => game.parts.get(name),
            None if ent.is_player => fallback_player_mesh.as_ref(),
            None => None,
        };
        let Some(mesh) = mesh_opt else { continue };
        let anim = ent
            .prefab_id
            .and_then(|pid| prefab_anims.get(&pid).copied())
            .unwrap_or(VisualAnim::None);
        let posed = skinned.get(&ent.entity_id);
        let mesh = posed.map_or(mesh, |p| &p.0);
        let (pos, rot, scale) = apply_visual_anim(
            V3(ent.position[0], ent.position[1], ent.position[2]),
            posed.map_or(ent.rotation, |p| p.2),
            anim,
            t_secs,
        );
        shadow_map.rasterize_mesh(mesh, pos, rot, scale);
    }

    // 4. Render opaque pass first, then transparent/trigger pass (per-triangle material support!)
    for transparent_pass in [false, true] {
        for ent in &snapshot.entities {
            if let Some(ref rname) = ent.rig_name {
                if let (Some(rig), Some(lnorms)) =
                    (game.rigs.get(rname), rig_limb_normals.get(rname.as_str()))
                {
                    let (root_pos, root_rot, pose) = eval_entity_rig_state(ent, rig, t_secs);
                    for (limb, vnorms) in rig.limbs.iter().zip(lnorms.iter()) {
                        let any_matching = if ent.is_trigger {
                            transparent_pass
                        } else {
                            limb.mesh
                                .material_palette()
                                .iter()
                                .any(|m| (m.opacity < 0.99) == transparent_pass)
                        };
                        if !any_matching {
                            continue;
                        }
                        let (lpos, lrot) =
                            rig_limb_world_transform(root_pos, root_rot, limb, &pose);
                        rasterize_mesh(
                            &limb.mesh,
                            vnorms,
                            &game.textures,
                            lpos,
                            lrot,
                            1.0,
                            ent.is_trigger,
                            transparent_pass,
                            &cam,
                            &sky,
                            &shadow_map,
                            &point_lights,
                            w,
                            h,
                            &mut color_buf,
                            &mut depth_buf,
                        );
                    }
                    continue;
                }
            }

            let (mesh_opt, vnorms_opt) = match &ent.part_name {
                Some(name) => (
                    game.parts.get(name),
                    part_normals.get(name.as_str()).map(|v| v.as_slice()),
                ),
                None if ent.is_player => (
                    fallback_player_mesh.as_ref(),
                    fallback_player_normals.as_deref(),
                ),
                None => (None, None),
            };
            let (Some(mesh), Some(vnorms)) = (mesh_opt, vnorms_opt) else {
                continue;
            };

            let posed = skinned.get(&ent.entity_id);
            let (mesh, vnorms) = match posed {
                Some(p) => (&p.0, p.1.as_slice()),
                None => (mesh, vnorms),
            };

            // Quick coarse skip if entire mesh only belongs to the other pass
            let any_matching = if ent.is_trigger {
                transparent_pass
            } else {
                mesh.material_palette()
                    .iter()
                    .any(|m| (m.opacity < 0.99) == transparent_pass)
            };
            if !any_matching {
                continue;
            }

            let anim = ent
                .prefab_id
                .and_then(|pid| prefab_anims.get(&pid).copied())
                .unwrap_or(VisualAnim::None);
            let (pos, rot, scale) = apply_visual_anim(
                V3(ent.position[0], ent.position[1], ent.position[2]),
                posed.map_or(ent.rotation, |p| p.2),
                anim,
                t_secs,
            );

            rasterize_mesh(
                mesh,
                vnorms,
                &game.textures,
                pos,
                rot,
                scale,
                ent.is_trigger,
                transparent_pass,
                &cam,
                &sky,
                &shadow_map,
                &point_lights,
                w,
                h,
                &mut color_buf,
                &mut depth_buf,
            );
        }
    }

    // 4b. Fast depth-buffer Screen-Space Ambient Occlusion (3D scenes)
    if cam.ortho_half_h.is_none() {
        apply_ssao(&mut color_buf, &depth_buf, w, h);
    }

    // 4c. Glowing motion trails, volumetric VFX bursts & weather streaks/particles
    if !snapshot.trails.is_empty() {
        draw_entity_trails(&snapshot.trails, &cam, w, h, &mut color_buf, &depth_buf);
    }
    if !snapshot.vfx.is_empty() {
        draw_vfx_billboards(&snapshot.vfx, &cam, w, h, &mut color_buf, &depth_buf);
    }
    draw_weather_overlay(&snapshot.weather, t_secs, w, h, &mut color_buf);

    // 5. Post-process cinematic emissive bloom (half-res separable Gaussian glow)
    apply_bloom(&mut color_buf, w, h);

    // 6. Subtle vignette + ACES filmic tone mapping + sRGB gamma encoding
    let mut rgba = Vec::with_capacity(w * h * 4);
    let inv_w = 2.0 / (w as f32);
    let inv_h = 2.0 / (h as f32);
    for y in 0..h {
        let ny = y as f32 * inv_h - 1.0;
        let row = y * w;
        for x in 0..w {
            let nx = x as f32 * inv_w - 1.0;
            let vig = (1.0 - 0.14 * (nx * nx + ny * ny)).clamp(0.72, 1.0);
            let c = color_buf[row + x];
            rgba.push(aces_to_u8(c[0] * vig));
            rgba.push(aces_to_u8(c[1] * vig));
            rgba.push(aces_to_u8(c[2] * vig));
            rgba.push(255);
        }
    }
    if !snapshot.healthbars.is_empty() {
        draw_healthbars(&snapshot.healthbars, &cam, w, h, &mut rgba);
    }
    if !snapshot.floating_texts.is_empty() {
        draw_floating_texts(&snapshot.floating_texts, &cam, w, h, &mut rgba);
    }
    if opts.show_hud {
        hud::draw_hud_overlay(&mut rgba, w, h, game, snapshot);
        if let Some(ref toast) = snapshot.toast {
            hud::draw_toast_banner(&mut rgba, w, h, &toast.text);
        }
        if let Some(ref dlg) = snapshot.dialogue {
            hud::draw_dialogue_box(&mut rgba, w, h, &dlg.speaker, &dlg.text);
        }
    }
    rgba
}

/// Breakdown of CPU render vs PNG encoding time in milliseconds.
#[derive(Debug, Clone, Copy, Default)]
pub struct RenderTimings {
    pub draw_ms: u64,
    pub encode_ms: u64,
}

/// Render a `SceneSnapshot` directly to a PNG file on disk, returning separate draw and PNG encode timings.
pub fn render_snapshot_to_png_timed(
    game: &CompiledGame,
    snapshot: &SceneSnapshot,
    cam_cfg: &CameraConfig,
    opts: RenderOptions,
    out_path: &Path,
) -> Result<RenderTimings, String> {
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create dir: {}", e))?;
        }
    }
    let t_draw = std::time::Instant::now();
    let rgba = render_snapshot_rgba(game, snapshot, cam_cfg, opts);
    let draw_ms = t_draw.elapsed().as_millis() as u64;

    let t_enc = std::time::Instant::now();
    let file = File::create(out_path)
        .map_err(|e| format!("failed to create '{}': {}", out_path.display(), e))?;
    let w = BufWriter::new(file);
    let mut encoder = png::Encoder::new(w, opts.width, opts.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("png header error: {}", e))?;
    writer
        .write_image_data(&rgba)
        .map_err(|e| format!("png write error: {}", e))?;
    let encode_ms = t_enc.elapsed().as_millis() as u64;
    Ok(RenderTimings { draw_ms, encode_ms })
}

/// Render a `SceneSnapshot` directly to a PNG file on disk.
pub fn render_snapshot_to_png(
    game: &CompiledGame,
    snapshot: &SceneSnapshot,
    cam_cfg: &CameraConfig,
    opts: RenderOptions,
    out_path: &Path,
) -> Result<(), String> {
    render_snapshot_to_png_timed(game, snapshot, cam_cfg, opts, out_path).map(|_| ())
}

/// Multiply two unit quaternions `a * b` in `[x, y, z, w]` format.
#[inline]
fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

#[inline]
fn apply_visual_anim(pos: V3, rot: [f32; 4], anim: VisualAnim, t_secs: f32) -> (V3, [f32; 4], f32) {
    match anim {
        VisualAnim::None => (pos, rot, 1.0),
        VisualAnim::Spin { deg_per_sec } => {
            let half = (deg_per_sec * t_secs).to_radians() * 0.5;
            let qy = [0.0, half.sin(), 0.0, half.cos()];
            (pos, quat_mul(rot, qy), 1.0)
        }
        VisualAnim::Bob { amp, hz } => {
            let dy = (t_secs * hz * std::f32::consts::TAU).sin() * amp;
            (V3(pos.0, pos.1 + dy, pos.2), rot, 1.0)
        }
        VisualAnim::SpinBob {
            deg_per_sec,
            amp,
            hz,
        } => {
            let half = (deg_per_sec * t_secs).to_radians() * 0.5;
            let qy = [0.0, half.sin(), 0.0, half.cos()];
            let dy = (t_secs * hz * std::f32::consts::TAU).sin() * amp;
            (V3(pos.0, pos.1 + dy, pos.2), quat_mul(rot, qy), 1.0)
        }
        VisualAnim::Pulse { amp, hz } => {
            let sc = (1.0 + (t_secs * hz * std::f32::consts::TAU).sin() * amp).max(0.25);
            (pos, rot, sc)
        }
    }
}

#[derive(Clone, Copy)]
struct ClipVert {
    cam: V3,
    world: V3,
    normal: V3,
    uv: [f32; 2],
}

#[allow(clippy::too_many_arguments)]
fn rasterize_mesh(
    mesh: &GeomMesh,
    vnorms: &[[f32; 3]],
    textures: &[vsdbox_geom::texture::TextureAsset],
    pos: V3,
    rot: [f32; 4],
    scale: f32,
    is_trigger: bool,
    transparent_pass: bool,
    cam: &CameraBasis,
    sky: &SkyColors,
    shadow_map: &ShadowMap,
    point_lights: &[PointLight],
    w: usize,
    h: usize,
    color_buf: &mut [[f32; 3]],
    depth_buf: &mut [f32],
) {
    let wf = w as f32;
    let hf = h as f32;
    const Z_NEAR: f32 = 0.15;
    let bb = mesh.aabb();
    let bb_size = [
        (bb.max[0] - bb.min[0]).max(1e-4),
        (bb.max[1] - bb.min[1]).max(1e-4),
        (bb.max[2] - bb.min[2]).max(1e-4),
    ];

    for (ti, &[i0, i1, i2]) in mesh.triangles.iter().enumerate() {
        let mat = mesh.tri_material(ti);
        let tri_transparent = mat.opacity < 0.99 || is_trigger;
        if tri_transparent != transparent_pass {
            continue;
        }
        let tex = mat
            .texture_id
            .and_then(|tid| textures.get(tid as usize));

        let lp0 = mesh.positions[i0 as usize];
        let lp1 = mesh.positions[i1 as usize];
        let lp2 = mesh.positions[i2 as usize];

        let p0 = quat_rotate(rot, arr_to_v3(lp0).mul(scale)).add(pos);
        let p1 = quat_rotate(rot, arr_to_v3(lp1).mul(scale)).add(pos);
        let p2 = quat_rotate(rot, arr_to_v3(lp2).mul(scale)).add(pos);

        let e1 = p1.sub(p0);
        let e2 = p2.sub(p0);
        let raw_n = e1.cross(e2);
        let n_len = raw_n.len();
        if n_len < 1e-6 {
            continue;
        }
        let face_n = raw_n.mul(1.0 / n_len);
        let ortho_view_dir = cam.ortho_half_h.map(|_| cam.forward.mul(-1.0));
        let center_view = if let Some(ovd) = ortho_view_dir {
            ovd
        } else {
            let center = p0.add(p1).add(p2).mul(1.0 / 3.0);
            cam.eye.sub(center).norm()
        };
        let flipped = face_n.dot(center_view) <= 0.0;
        if flipped && !transparent_pass {
            continue;
        }

        // Use authored UVs (e.g. from `.glb`) when present; otherwise fall back to local box-projected UVs
        let has_authored_uvs = !mesh.uvs.is_empty() && mesh.uvs.len() == mesh.positions.len();
        let (uv0, uv1, uv2) = if tex.is_some() {
            if has_authored_uvs {
                (
                    mesh.uvs[i0 as usize],
                    mesh.uvs[i1 as usize],
                    mesh.uvs[i2 as usize],
                )
            } else {
                let le1 = arr_to_v3(lp1).sub(arr_to_v3(lp0));
                let le2 = arr_to_v3(lp2).sub(arr_to_v3(lp0));
                let ln = le1.cross(le2);
                let ax = ln.0.abs();
                let ay = ln.1.abs();
                let az = ln.2.abs();
                let proj_uv = |lp: [f32; 3]| -> [f32; 2] {
                    if az >= ax && az >= ay {
                        [
                            (lp[0] - bb.min[0]) / bb_size[0],
                            1.0 - (lp[1] - bb.min[1]) / bb_size[1],
                        ]
                    } else if ax >= ay {
                        [
                            (lp[2] - bb.min[2]) / bb_size[2],
                            1.0 - (lp[1] - bb.min[1]) / bb_size[1],
                        ]
                    } else {
                        [
                            (lp[0] - bb.min[0]) / bb_size[0],
                            (lp[2] - bb.min[2]) / bb_size[2],
                        ]
                    }
                };
                (proj_uv(lp0), proj_uv(lp1), proj_uv(lp2))
            }
        } else {
            ([0.0, 0.0], [0.0, 0.0], [0.0, 0.0])
        };

        let base_idx = ti * 3;
        let (mut n0, mut n1, mut n2) = if base_idx + 2 < vnorms.len() {
            (
                quat_rotate(rot, arr_to_v3(vnorms[base_idx])).norm(),
                quat_rotate(rot, arr_to_v3(vnorms[base_idx + 1])).norm(),
                quat_rotate(rot, arr_to_v3(vnorms[base_idx + 2])).norm(),
            )
        } else {
            (face_n, face_n, face_n)
        };
        if flipped {
            n0 = n0.mul(-1.0);
            n1 = n1.mul(-1.0);
            n2 = n2.mul(-1.0);
        }

        let v0 = ClipVert {
            cam: cam.world_to_cam(p0),
            world: p0,
            normal: n0,
            uv: uv0,
        };
        let v1 = ClipVert {
            cam: cam.world_to_cam(p1),
            world: p1,
            normal: n1,
            uv: uv1,
        };
        let v2 = ClipVert {
            cam: cam.world_to_cam(p2),
            world: p2,
            normal: n2,
            uv: uv2,
        };

        let clipped = clip_tri_near(v0, v1, v2, Z_NEAR);
        if clipped.is_empty() {
            continue;
        }

        let alpha = if is_trigger {
            mat.opacity.min(0.45)
        } else {
            mat.opacity
        };

        for (a, b, c) in clipped {
            let s0 = cam.project(a.cam, wf, hf);
            let s1 = cam.project(b.cam, wf, hf);
            let s2 = cam.project(c.cam, wf, hf);

            rasterize_screen_tri_pbr(
                s0,
                s1,
                s2,
                a.world,
                b.world,
                c.world,
                a.normal,
                b.normal,
                c.normal,
                a.uv,
                b.uv,
                c.uv,
                tex,
                mat,
                alpha,
                transparent_pass,
                cam.eye,
                ortho_view_dir,
                sky,
                shadow_map,
                point_lights,
                w,
                h,
                color_buf,
                depth_buf,
            );
        }
    }
}

/// Evaluate triplanar procedural PBR surface detail and micro-bump normal perturbation at a world-space point.
/// Returns `(linear_base_rgb, roughness, emissive_rgb, bumped_world_normal)`.
#[inline]
fn eval_procedural_material(
    wp: V3,
    n: V3,
    mat: &Material,
) -> ([f32; 3], f32, [f32; 3], V3) {
    let base_lin = [
        mat.color[0].clamp(0.0, 1.0).powf(2.2),
        mat.color[1].clamp(0.0, 1.0).powf(2.2),
        mat.color[2].clamp(0.0, 1.0).powf(2.2),
    ];
    let scale = mat.pattern_scale.max(0.05);

    // Choose dominant triplanar 2D UV coordinates (u, v) and tangent basis (t_u, t_v)
    let ax = n.0.abs();
    let ay = n.1.abs();
    let az = n.2.abs();
    let (u, v, t_u, t_v) = if ay >= ax && ay >= az {
        (wp.0 * scale, wp.2 * scale, V3(1.0, 0.0, 0.0), V3(0.0, 0.0, 1.0))
    } else if ax >= az {
        (wp.2 * scale, wp.1 * scale, V3(0.0, 0.0, 1.0), V3(0.0, 1.0, 0.0))
    } else {
        (wp.0 * scale, wp.1 * scale, V3(1.0, 0.0, 0.0), V3(0.0, 1.0, 0.0))
    };

    let mut col = base_lin;
    let mut rough = mat.roughness.clamp(0.05, 0.99);
    let mut emissive = [
        base_lin[0] * mat.emissive * 2.4,
        base_lin[1] * mat.emissive * 2.4,
        base_lin[2] * mat.emissive * 2.4,
    ];
    let mut du = 0.0f32;
    let mut dv = 0.0f32;

    match mat.pattern {
        SurfacePattern::Solid => {}
        SurfacePattern::Asphalt => {
            // Coarse road aggregate + wet specular rain streaks + micro-bump
            let g1 = value_noise_2d(u * 4.5, v * 4.5);
            let g2 = value_noise_2d(u * 14.0, v * 14.0);
            let gx = value_noise_2d(u * 14.0 + 0.35, v * 14.0) - g2;
            let gy = value_noise_2d(u * 14.0, v * 14.0 + 0.35) - g2;
            let puddle = value_noise_2d(u * 0.35, v * 0.25);
            let grain = 0.78 + 0.28 * g1 + 0.14 * g2;
            for ch in 0..3 {
                col[ch] *= grain;
            }
            if puddle > 0.56 {
                let wet = ((puddle - 0.56) / 0.44).clamp(0.0, 1.0);
                for ch in 0..3 {
                    col[ch] *= 1.0 - 0.38 * wet;
                }
                rough = rough * (1.0 - wet) + 0.10 * wet;
                du = gx * 0.14 * (1.0 - wet);
                dv = gy * 0.14 * (1.0 - wet);
            } else {
                rough = (rough + 0.18 * (g2 - 0.5)).clamp(0.18, 0.92);
                du = gx * 0.22;
                dv = gy * 0.22;
            }
        }
        SurfacePattern::Grid => {
            let fx = (u * 0.5).rem_euclid(1.0);
            let fy = (v * 0.5).rem_euclid(1.0);
            let d = fx.min(1.0 - fx).min(fy.min(1.0 - fy));
            if d < 0.032 {
                for ch in 0..3 {
                    col[ch] = col[ch] * 1.45 + 0.04;
                    emissive[ch] += (base_lin[ch] * 0.8 + 0.06) * 0.85;
                }
                rough = 0.20;
            } else if d < 0.07 {
                for ch in 0..3 {
                    col[ch] *= 0.72;
                }
                if fx < 0.07 {
                    du = -0.25;
                } else if fx > 0.93 {
                    du = 0.25;
                }
                if fy < 0.07 {
                    dv = -0.25;
                } else if fy > 0.93 {
                    dv = 0.25;
                }
            }
        }
        SurfacePattern::Windows => {
            if ay < 0.55 {
                let cell_x = (u * 0.42).floor() as i32;
                let cell_y = (v * 0.30).floor() as i32;
                let fx = (u * 0.42).rem_euclid(1.0);
                let fy = (v * 0.30).rem_euclid(1.0);
                let in_pane = fx > 0.16 && fx < 0.84 && fy > 0.22 && fy < 0.78;
                if in_pane {
                    let h = hash2i(cell_x, cell_y);
                    if h > 0.64 {
                        let tint = if h > 0.90 {
                            [1.15, 0.28, 0.68]
                        } else if h > 0.77 {
                            [0.24, 0.88, 1.25]
                        } else {
                            [1.20, 0.82, 0.38]
                        };
                        let strength = 0.65 + (h - 0.64) * 2.4;
                        for ch in 0..3 {
                            col[ch] = tint[ch] * 0.35;
                            emissive[ch] += tint[ch] * strength;
                        }
                        rough = 0.14;
                    } else {
                        for ch in 0..3 {
                            col[ch] *= 0.55;
                        }
                        rough = 0.14;
                    }
                } else {
                    for ch in 0..3 {
                        col[ch] *= 0.85;
                    }
                    rough = 0.65;
                    if (fx - 0.16).abs() < 0.04 {
                        du = 0.28;
                    } else if (fx - 0.84).abs() < 0.04 {
                        du = -0.28;
                    }
                    if (fy - 0.22).abs() < 0.04 {
                        dv = 0.28;
                    } else if (fy - 0.78).abs() < 0.04 {
                        dv = -0.28;
                    }
                }
            } else {
                let nval = value_noise_2d(u * 0.8, v * 0.8);
                for ch in 0..3 {
                    col[ch] *= 0.75 + 0.25 * nval;
                }
                rough = 0.75;
            }
        }
        SurfacePattern::BrushedMetal => {
            let streak = value_noise_2d(u * 1.6, v * 22.0);
            let streak_y = value_noise_2d(u * 1.6, v * 22.0 + 0.4) - streak;
            let seam_x = (u * 0.45).rem_euclid(1.0);
            let seam_y = (v * 0.45).rem_euclid(1.0);
            let seam = seam_x < 0.025 || seam_y < 0.025;
            let mul = if seam { 0.58 } else { 0.86 + 0.24 * streak };
            for ch in 0..3 {
                col[ch] *= mul;
            }
            rough = (rough + (streak - 0.5) * 0.14).clamp(0.10, 0.75);
            dv = streak_y * 0.15;
            if seam_x < 0.025 {
                du = -0.35;
            }
            if seam_y < 0.025 {
                dv = -0.35;
            }
        }
        SurfacePattern::Carbon => {
            let cx = (u * 10.0).floor() as i32;
            let cy = (v * 10.0).floor() as i32;
            let fx = (u * 10.0).rem_euclid(1.0) - 0.5;
            let fy = (v * 10.0).rem_euclid(1.0) - 0.5;
            let weave = ((cx + cy) & 1) == 0;
            let f = if weave { 1.18 } else { 0.68 };
            for ch in 0..3 {
                col[ch] *= f;
            }
            rough = if weave {
                (rough * 0.75).max(0.12)
            } else {
                (rough * 1.25).min(0.75)
            };
            du = if weave { fx * 0.22 } else { -fx * 0.14 };
            dv = if weave { -fy * 0.14 } else { fy * 0.22 };
        }
        SurfacePattern::Checker => {
            let cx = u.floor() as i32;
            let cy = v.floor() as i32;
            let alt = ((cx + cy) & 1) == 0;
            let f = if alt { 1.15 } else { 0.32 };
            for ch in 0..3 {
                col[ch] *= f;
            }
        }
        SurfacePattern::Concrete => {
            let n1 = value_noise_2d(u * 1.8, v * 1.8);
            let n2 = value_noise_2d(u * 7.5, v * 7.5);
            let nx = value_noise_2d(u * 7.5 + 0.3, v * 7.5) - n2;
            let ny = value_noise_2d(u * 7.5, v * 7.5 + 0.3) - n2;
            let seam_x = (u * 0.35).rem_euclid(1.0);
            let seam_y = (v * 0.35).rem_euclid(1.0);
            let seam = seam_x < 0.02 || seam_y < 0.02;
            let f = if seam {
                0.68
            } else {
                0.80 + 0.25 * n1 + 0.12 * n2
            };
            for ch in 0..3 {
                col[ch] *= f;
            }
            rough = (0.72 + 0.18 * n2).clamp(0.55, 0.96);
            du = nx * 0.24 + if seam_x < 0.02 { -0.35 } else { 0.0 };
            dv = ny * 0.24 + if seam_y < 0.02 { -0.35 } else { 0.0 };
        }
        SurfacePattern::Hex => {
            let hx = u * 1.8;
            let hy = v * 1.8;
            let row = (hy * 1.1547).floor();
            let rx = (hx + if (row as i32 & 1) != 0 { 0.5 } else { 0.0 }).rem_euclid(1.0) - 0.5;
            let ry = (hy * 1.1547).rem_euclid(1.0) - 0.5;
            let d = (rx.abs() * 1.15 + ry.abs() * 0.65).max(rx.abs());
            if d > 0.44 {
                for ch in 0..3 {
                    col[ch] *= 0.45;
                }
                rough = 0.7;
                du = rx.signum() * 0.28;
                dv = ry.signum() * 0.28;
            } else {
                let bevel = (1.0 - (d / 0.44).powi(4)) * 0.18 + 0.92;
                for ch in 0..3 {
                    col[ch] *= bevel;
                }
            }
        }
        SurfacePattern::Brick => {
            // Running-bond masonry bricks with recessed sandy mortar and per-brick shade variation
            let row_f = v * 2.4;
            let row_i = row_f.floor() as i32;
            let fy = row_f.rem_euclid(1.0);
            let stagger = if (row_i & 1) != 0 { 0.5 } else { 0.0 };
            let col_f = u * 1.2 + stagger;
            let col_i = col_f.floor() as i32;
            let fx = col_f.rem_euclid(1.0);
            let mortar_x = fx < 0.055 || fx > 0.945;
            let mortar_y = fy < 0.10 || fy > 0.90;
            if mortar_x || mortar_y {
                // Recessed mortar grout
                col = [
                    base_lin[0] * 0.42 + 0.14,
                    base_lin[1] * 0.42 + 0.13,
                    base_lin[2] * 0.42 + 0.11,
                ];
                rough = 0.94;
                if fx < 0.055 {
                    du = 0.35;
                } else if fx > 0.945 {
                    du = -0.35;
                }
                if fy < 0.10 {
                    dv = 0.35;
                } else if fy > 0.90 {
                    dv = -0.35;
                }
            } else {
                let bhash = hash2i(col_i, row_i);
                let grain = value_noise_2d(u * 9.0, v * 9.0);
                let shade = 0.78 + 0.34 * bhash + 0.10 * (grain - 0.5);
                col[0] *= shade * (0.96 + 0.08 * bhash);
                col[1] *= shade * (0.94 + 0.06 * grain);
                col[2] *= shade * 0.92;
                rough = (0.68 + 0.20 * grain).clamp(0.55, 0.92);
                let gx = value_noise_2d(u * 9.0 + 0.3, v * 9.0) - grain;
                let gy = value_noise_2d(u * 9.0, v * 9.0 + 0.3) - grain;
                du = gx * 0.24;
                dv = gy * 0.24;
            }
        }
        SurfacePattern::Wood => {
            // Planked timber with organic warped wood grain rings
            let plank_i = (v * 1.4).floor() as i32;
            let py = (v * 1.4).rem_euclid(1.0);
            let phash = hash2i(plank_i, 17);
            let warp = value_noise_2d(u * 0.7 + phash * 5.0, v * 2.2) * 2.4;
            let rings = ((v * 8.5 + warp).sin() * 0.5 + 0.5).powf(1.4);
            let fine = value_noise_2d(u * 2.0, v * 18.0);
            let seam = py < 0.035 || py > 0.965;
            if seam {
                for ch in 0..3 {
                    col[ch] *= 0.38;
                }
                rough = 0.85;
                dv = if py < 0.035 { 0.38 } else { -0.38 };
            } else {
                let shade = (0.76 + 0.28 * rings + 0.12 * (fine - 0.5)) * (0.88 + 0.22 * phash);
                for ch in 0..3 {
                    col[ch] *= shade;
                }
                rough = (0.42 + 0.26 * (1.0 - rings)).clamp(0.30, 0.76);
                let rings_v = (((v + 0.04) * 8.5 + warp).sin() * 0.5 + 0.5) - rings;
                dv = rings_v * 0.22;
            }
        }
        SurfacePattern::Grass => {
            // Multi-scale lush meadow foliage + fine blades + sunlit hill slopes
            let macro_n = value_noise_2d(u * 0.22, v * 0.22);
            let mid_n = value_noise_2d(u * 1.4, v * 1.4);
            let blade = value_noise_2d(u * 11.0, v * 11.0);
            let bx = value_noise_2d(u * 11.0 + 0.35, v * 11.0) - blade;
            let by = value_noise_2d(u * 11.0, v * 11.0 + 0.35) - blade;
            let lush = 0.72 + 0.34 * macro_n + 0.16 * mid_n + 0.14 * (blade - 0.5);
            // Slight warm sunlit chlorophyll shift on high spots & rockier tint on steep slopes
            let slope = (1.0 - n.1.clamp(0.0, 1.0)).powf(1.6);
            let rock_col = [0.16, 0.15, 0.14];
            let grass_col = [
                col[0] * lush * (0.90 + 0.25 * macro_n),
                col[1] * lush * (0.98 + 0.12 * mid_n),
                col[2] * lush * 0.84,
            ];
            col = lerp3(grass_col, rock_col, (slope * 1.25).clamp(0.0, 0.78));
            rough = (0.80 + 0.14 * blade).clamp(0.68, 0.96);
            du = bx * 0.32;
            dv = by * 0.32;
        }
        SurfacePattern::Water => {
            // Glossy reflective water with layered directional wave ripples & subtle caustics
            let w1 = (u * 2.8 + v * 1.6 + value_noise_2d(u * 0.9, v * 0.9) * 2.2).sin();
            let w2 = (u * -1.9 + v * 3.4 + value_noise_2d(u * 1.6, v * 1.6) * 1.8).cos();
            let caustic = ((w1 * w2).abs()).powf(3.0);
            let depth_tint = 0.82 + 0.22 * (w1 * 0.5 + 0.5);
            col[0] = col[0] * depth_tint + caustic * 0.08;
            col[1] = col[1] * depth_tint + caustic * 0.14;
            col[2] = col[2] * (depth_tint + 0.08) + caustic * 0.16;
            rough = (0.055 + 0.045 * (1.0 - w1 * w1)).clamp(0.04, 0.14);
            // Smooth rippling wave normals catch specular sun glints and sky reflections!
            let dw1 = (u * 2.8 + v * 1.6 + value_noise_2d(u * 0.9, v * 0.9) * 2.2).cos();
            let dw2 = -(u * -1.9 + v * 3.4 + value_noise_2d(u * 1.6, v * 1.6) * 1.8).sin();
            du = dw1 * 0.09 - dw2 * 0.07;
            dv = dw1 * 0.06 + dw2 * 0.09;
        }
        SurfacePattern::Sand => {
            // Wind-sculpted desert/beach dune ripples + mineral micro-sparkle
            let warp = value_noise_2d(u * 0.5, v * 0.5) * 2.0;
            let ripple = (u * 3.6 + v * 0.8 + warp).sin();
            let grain = value_noise_2d(u * 16.0, v * 16.0);
            let shade = 0.86 + 0.14 * ripple + 0.10 * (grain - 0.5);
            for ch in 0..3 {
                col[ch] *= shade;
            }
            let glint = if grain > 0.92 { 0.20 } else { 0.0 };
            rough = (0.82 - glint + 0.10 * (grain - 0.5)).clamp(0.55, 0.95);
            let drip = (u * 3.6 + v * 0.8 + warp).cos();
            du = drip * 0.18;
            dv = drip * 0.05;
        }
        SurfacePattern::Marble => {
            // Polished veined architectural marble
            let fbm = value_noise_2d(u * 1.1, v * 1.1) * 0.65
                + value_noise_2d(u * 2.8, v * 2.8) * 0.35;
            let vein = (u * 1.4 + v * 0.9 + fbm * 4.2).sin().abs();
            let vein_sharp = (1.0 - vein).powf(5.0);
            let shade = 1.04 - 0.34 * vein_sharp + 0.06 * (fbm - 0.5);
            for ch in 0..3 {
                col[ch] *= shade;
            }
            // Subtle warm gold/grey vein tint
            col[0] += vein_sharp * 0.02;
            col[1] += vein_sharp * 0.015;
            rough = (0.12 + 0.16 * vein_sharp).clamp(0.08, 0.32);
            let gx = value_noise_2d(u * 2.8 + 0.25, v * 2.8) - value_noise_2d(u * 2.8, v * 2.8);
            du = gx * 0.08;
        }
    }

    let bumped_n = if du != 0.0 || dv != 0.0 {
        n.sub(t_u.mul(du)).sub(t_v.mul(dv)).norm()
    } else {
        n
    };

    (col, rough, emissive, bumped_n)
}

#[allow(clippy::too_many_arguments)]
fn rasterize_screen_tri_pbr(
    s0: (f32, f32, f32),
    s1: (f32, f32, f32),
    s2: (f32, f32, f32),
    wp0: V3,
    wp1: V3,
    wp2: V3,
    n0: V3,
    n1: V3,
    n2: V3,
    uv0: [f32; 2],
    uv1: [f32; 2],
    uv2: [f32; 2],
    texture: Option<&vsdbox_geom::texture::TextureAsset>,
    mat: &Material,
    alpha: f32,
    transparent: bool,
    eye: V3,
    ortho_view_dir: Option<V3>,
    sky: &SkyColors,
    shadow_map: &ShadowMap,
    point_lights: &[PointLight],
    w: usize,
    h: usize,
    color_buf: &mut [[f32; 3]],
    depth_buf: &mut [f32],
) {
    let min_x = s0.0.min(s1.0).min(s2.0).floor().max(0.0) as usize;
    let max_x = s0.0.max(s1.0).max(s2.0).ceil().min((w - 1) as f32) as usize;
    let min_y = s0.1.min(s1.1).min(s2.1).floor().max(0.0) as usize;
    let max_y = s0.1.max(s1.1).max(s2.1).ceil().min((h - 1) as f32) as usize;
    if min_x > max_x || min_y > max_y {
        return;
    }

    let area = edge_fn(s0.0, s0.1, s1.0, s1.1, s2.0, s2.1);
    if area.abs() < 1e-4 {
        return;
    }
    let inv_area = 1.0 / area;
    let inv_z0 = 1.0 / s0.2;
    let inv_z1 = 1.0 / s1.2;
    let inv_z2 = 1.0 / s2.2;

    // Pre-divide world positions, smooth normals, and UVs by z for perspective-correct interpolation
    let w0_z = wp0.mul(inv_z0);
    let w1_z = wp1.mul(inv_z1);
    let w2_z = wp2.mul(inv_z2);
    let n0_z = n0.mul(inv_z0);
    let n1_z = n1.mul(inv_z1);
    let n2_z = n2.mul(inv_z2);
    let uv0_z = [uv0[0] * inv_z0, uv0[1] * inv_z0];
    let uv1_z = [uv1[0] * inv_z1, uv1[1] * inv_z1];
    let uv2_z = [uv2[0] * inv_z2, uv2[1] * inv_z2];

    let metallic = mat.metallic.clamp(0.0, 1.0);
    let clearcoat = mat.clearcoat.clamp(0.0, 1.0);

    // Quick triangle AABB filter for point lights so each pixel only evaluates relevant lights!
    let tri_min = V3(
        wp0.0.min(wp1.0).min(wp2.0),
        wp0.1.min(wp1.1).min(wp2.1),
        wp0.2.min(wp1.2).min(wp2.2),
    );
    let tri_max = V3(
        wp0.0.max(wp1.0).max(wp2.0),
        wp0.1.max(wp1.1).max(wp2.1),
        wp0.2.max(wp1.2).max(wp2.2),
    );
    let mut local_lights = [0usize; 16];
    let mut local_light_count = 0usize;
    for (li, pl) in point_lights.iter().enumerate() {
        if local_light_count >= 16 {
            break;
        }
        let dx = if pl.pos.0 < tri_min.0 {
            tri_min.0 - pl.pos.0
        } else if pl.pos.0 > tri_max.0 {
            pl.pos.0 - tri_max.0
        } else {
            0.0
        };
        let dy = if pl.pos.1 < tri_min.1 {
            tri_min.1 - pl.pos.1
        } else if pl.pos.1 > tri_max.1 {
            pl.pos.1 - tri_max.1
        } else {
            0.0
        };
        let dz = if pl.pos.2 < tri_min.2 {
            tri_min.2 - pl.pos.2
        } else if pl.pos.2 > tri_max.2 {
            pl.pos.2 - tri_max.2
        } else {
            0.0
        };
        if dx * dx + dy * dy + dz * dz < pl.radius * pl.radius {
            local_lights[local_light_count] = li;
            local_light_count += 1;
        }
    }

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        let row = y * w;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let b0 = edge_fn(s1.0, s1.1, s2.0, s2.1, px, py) * inv_area;
            let b1 = edge_fn(s2.0, s2.1, s0.0, s0.1, px, py) * inv_area;
            let b2 = 1.0 - b0 - b1;
            if b0 < 0.0 || b1 < 0.0 || b2 < 0.0 {
                continue;
            }

            let (z, wp, interp_n, uv) = if ortho_view_dir.is_some() {
                let z = b0 * s0.2 + b1 * s1.2 + b2 * s2.2;
                let wp = V3(
                    b0 * wp0.0 + b1 * wp1.0 + b2 * wp2.0,
                    b0 * wp0.1 + b1 * wp1.1 + b2 * wp2.1,
                    b0 * wp0.2 + b1 * wp1.2 + b2 * wp2.2,
                );
                let vn = V3(
                    b0 * n0.0 + b1 * n1.0 + b2 * n2.0,
                    b0 * n0.1 + b1 * n1.1 + b2 * n2.1,
                    b0 * n0.2 + b1 * n1.2 + b2 * n2.2,
                )
                .norm();
                let uv = [
                    b0 * uv0[0] + b1 * uv1[0] + b2 * uv2[0],
                    b0 * uv0[1] + b1 * uv1[1] + b2 * uv2[1],
                ];
                (z, wp, vn, uv)
            } else {
                let inv_z = b0 * inv_z0 + b1 * inv_z1 + b2 * inv_z2;
                if inv_z <= 0.0 {
                    continue;
                }
                let z = 1.0 / inv_z;
                let wp = V3(
                    (b0 * w0_z.0 + b1 * w1_z.0 + b2 * w2_z.0) * z,
                    (b0 * w0_z.1 + b1 * w1_z.1 + b2 * w2_z.1) * z,
                    (b0 * w0_z.2 + b1 * w1_z.2 + b2 * w2_z.2) * z,
                );
                let vn = V3(
                    (b0 * n0_z.0 + b1 * n1_z.0 + b2 * n2_z.0) * z,
                    (b0 * n0_z.1 + b1 * n1_z.1 + b2 * n2_z.1) * z,
                    (b0 * n0_z.2 + b1 * n1_z.2 + b2 * n2_z.2) * z,
                )
                .norm();
                let uv = [
                    (b0 * uv0_z[0] + b1 * uv1_z[0] + b2 * uv2_z[0]) * z,
                    (b0 * uv0_z[1] + b1 * uv1_z[1] + b2 * uv2_z[1]) * z,
                ];
                (z, wp, vn, uv)
            };

            let idx = row + x;
            if z >= depth_buf[idx] {
                continue;
            }

            let (mut base, rough, emissive, normal) = eval_procedural_material(wp, interp_n, mat);
            let mut eff_alpha = alpha;
            if let Some(tex) = texture {
                let s = tex.sample_uv(uv[0], uv[1]);
                eff_alpha *= s[3];
                if eff_alpha < 0.08 {
                    continue;
                }
                base[0] *= s[0].powf(2.2);
                base[1] *= s[1].powf(2.2);
                base[2] *= s[2].powf(2.2);
            }
            let (view_dir, dist) = if let Some(ovd) = ortho_view_dir {
                (ovd, z)
            } else {
                let to_eye = eye.sub(wp);
                let d = to_eye.len();
                let vd = if d > 1e-5 {
                    to_eye.mul(1.0 / d)
                } else {
                    V3(0.0, 0.0, 1.0)
                };
                (vd, d)
            };

            let ndotl = normal.dot(sky.sun_dir).max(0.0);
            let hemi_t = normal.1 * 0.5 + 0.5;
            let ambient = lerp3(sky.ambient_ground, sky.ambient_sky, hemi_t);

            // Shadowed directional key light + PBR Schlick-Fresnel specular
            let shadow = if ndotl > 0.0 && !transparent {
                shadow_map.sample_pcf(wp, interp_n, ndotl)
            } else {
                1.0
            };
            let half_v = sky.sun_dir.add(view_dir).norm();
            let ndoth = normal.dot(half_v).max(0.0);
            let ndotv = normal.dot(view_dir).max(0.001);
            let shininess = ((1.0 - rough) * (1.0 - rough) * 110.0).max(4.0);
            let spec_norm = (shininess + 8.0) * 0.04;
            let spec_sun = ndoth.powf(shininess) * spec_norm * (1.0 - rough * 0.65) * shadow;

            // Environment Fresnel sky reflection (huge boost on wet asphalt, water & metallic hulls)
            let fresnel = (1.0 - ndotv).powi(5);
            let refl_dir = normal.mul(2.0 * ndotv).sub(view_dir);
            let env_col = if refl_dir.1 >= 0.0 {
                lerp3(sky.horizon, sky.zenith, refl_dir.1.clamp(0.0, 1.0).powf(0.6))
            } else {
                sky.ground
            };
            let env_strength =
                (1.0 - rough) * (1.0 - rough) * (0.16 + 0.56 * metallic + 0.48 * fresnel);

            // Optional secondary clearcoat gloss lobe (lacquered paint, vehicles, marble, sci-fi armor)
            let cc_fres = 0.04 + 0.96 * fresnel;
            let cc_spec = if clearcoat > 0.001 {
                ndoth.powf(210.0) * 9.5 * shadow * clearcoat * cc_fres
            } else {
                0.0
            };
            let cc_env = clearcoat * cc_fres * 0.55;

            let mut col = [0.0f32; 3];
            for ch in 0..3 {
                let f0 = 0.04 * (1.0 - metallic) + base[ch] * metallic;
                let fres_ch = f0 + (1.0 - f0) * fresnel;
                let diff = base[ch]
                    * (1.0 - metallic * 0.72)
                    * (ambient[ch] + sky.sun_color[ch] * ndotl * 1.15 * shadow);
                let spec = sky.sun_color[ch] * (fres_ch * spec_sun + cc_spec);
                let env_refl = env_col[ch] * ((0.35 + 0.65 * fres_ch) * env_strength + cc_env);
                col[ch] = diff + spec + env_refl + emissive[ch];
            }

            // Local point lights & emissive neon reflections
            for i in 0..local_light_count {
                let pl = &point_lights[local_lights[i]];
                let to_l = pl.pos.sub(wp);
                let d_sq = to_l.dot(to_l);
                if d_sq >= pl.radius * pl.radius || d_sq < 1e-6 {
                    continue;
                }
                let inv_d = 1.0 / d_sq.sqrt();
                let l_dir = to_l.mul(inv_d);
                let l_ndotl = normal.dot(l_dir).max(0.0);
                if l_ndotl <= 0.0 {
                    continue;
                }
                let smooth_edge = (1.0 - d_sq * pl.inv_radius_sq).max(0.0);
                let atten = (smooth_edge * smooth_edge) / (1.0 + d_sq * 0.14);

                let l_half = l_dir.add(view_dir).norm();
                let l_ndoth = normal.dot(l_half).max(0.0);
                let l_spec = l_ndoth.powf(shininess) * spec_norm * (1.0 - rough * 0.6);

                for ch in 0..3 {
                    let f0 = 0.04 * (1.0 - metallic) + base[ch] * metallic;
                    let lc = pl.color[ch] * atten;
                    col[ch] += lc
                        * (base[ch] * (1.0 - metallic * 0.65) * l_ndotl * 0.85
                            + f0 * l_spec * 1.6);
                }
            }

            // Atmospheric distance + subtle height fog (emissives cut slightly through fog)
            let fog_t = (1.0 - (-dist * sky.fog_density).exp()).clamp(0.0, 0.72);
            let em_cut = (1.0 - mat.emissive * 0.45).clamp(0.35, 1.0);
            let shaded = lerp3(col, sky.fog_color, fog_t * em_cut);

            if transparent {
                let bg = color_buf[idx];
                color_buf[idx] = [
                    bg[0] * (1.0 - eff_alpha) + shaded[0] * eff_alpha,
                    bg[1] * (1.0 - eff_alpha) + shaded[1] * eff_alpha,
                    bg[2] * (1.0 - eff_alpha) + shaded[2] * eff_alpha,
                ];
            } else {
                depth_buf[idx] = z;
                color_buf[idx] = shaded;
            }
        }
    }
}

/// Fast screen-space ambient occlusion from the linear depth buffer.
/// Adds crisp contact grounding and depth in corners, creases, and terrain folds.
fn apply_ssao(color_buf: &mut [[f32; 3]], depth_buf: &[f32], w: usize, h: usize) {
    let rad_s = ((w as f32) / 160.0).clamp(3.0, 9.0);
    let r1 = rad_s.round() as i32;
    let r2 = (rad_s * 1.8).round() as i32;
    let offsets: [(i32, i32); 8] = [
        (r1, 0),
        (-r1, 0),
        (0, r1),
        (0, -r1),
        (r2, r2),
        (-r2, r2),
        (r2, -r2),
        (-r2, -r2),
    ];
    let wi = w as i32;
    let hi = h as i32;

    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let z = depth_buf[row + x];
            if !z.is_finite() || z > 160.0 {
                continue;
            }
            let bias = (0.04 + z * 0.008).min(0.45);
            let range = (0.85 + z * 0.085).min(6.5);
            let mut occ = 0.0f32;
            for &(dx, dy) in &offsets {
                let nx = (x as i32 + dx).clamp(0, wi - 1) as usize;
                let ny = (y as i32 + dy).clamp(0, hi - 1) as usize;
                let nz = depth_buf[ny * w + nx];
                if nz.is_finite() {
                    let dz = z - nz;
                    if dz > bias && dz < range {
                        let falloff = 1.0 - (dz / range);
                        occ += falloff * falloff;
                    }
                }
            }
            let ao = (1.0 - (occ * (1.0 / 8.0)) * 0.72).clamp(0.54, 1.0);
            let c = &mut color_buf[row + x];
            c[0] *= ao;
            c[1] *= ao;
            c[2] *= ao;
        }
    }
}

/// Draw volumetric HDR VFX billboards (explosions, shockwave rings, sparks, smoke) before bloom.
fn draw_vfx_billboards(
    events: &[vsdbox_sim::VfxEvent],
    cam: &CameraBasis,
    w: usize,
    h: usize,
    color_buf: &mut [[f32; 3]],
    depth_buf: &[f32],
) {
    let wf = w as f32;
    let hf = h as f32;

    for ev in events {
        let wp = V3(ev.position[0], ev.position[1], ev.position[2]);
        let cp = cam.world_to_cam(wp);
        if cp.2 < 0.2 {
            continue;
        }
        let (sx, sy, z) = cam.project(cp, wf, hf);
        let max_age = match ev.kind.as_str() {
            "smoke" | "dust" => 0.65,
            "ring" => 0.45,
            _ => 0.50,
        };
        let t = (ev.age_secs / max_age).clamp(0.0, 1.0);
        if t >= 1.0 {
            continue;
        }
        let fade = (1.0 - t) * (1.0 - t);
        let world_r = match ev.kind.as_str() {
            "ring" => ev.scale * (0.45 + t * 2.8),
            "smoke" | "dust" => ev.scale * (0.55 + t * 1.4),
            "explosion" => ev.scale * (0.65 + t * 1.15),
            _ => ev.scale * (0.40 + t * 0.65),
        }
        .clamp(0.15, 16.0);

        let px_r = if let Some(half_h) = cam.ortho_half_h {
            (world_r / half_h) * (hf * 0.5)
        } else {
            (world_r / (z * cam.tan_half_fov)) * (hf * 0.5)
        }
        .clamp(2.0, wf * 0.48);

        let min_x = (sx - px_r).floor().max(0.0) as usize;
        let max_x = (sx + px_r).ceil().min((w - 1) as f32) as usize;
        let min_y = (sy - px_r).floor().max(0.0) as usize;
        let max_y = (sy + px_r).ceil().min((h - 1) as f32) as usize;
        if min_x > max_x || min_y > max_y {
            continue;
        }

        let base_col = [
            ev.color[0].clamp(0.0, 1.0).powf(2.2),
            ev.color[1].clamp(0.0, 1.0).powf(2.2),
            ev.color[2].clamp(0.0, 1.0).powf(2.2),
        ];
        let inv_r = 1.0 / px_r;
        let depth_slop = world_r * 0.75;

        for y in min_y..=max_y {
            let dy = (y as f32 + 0.5 - sy) * inv_r;
            let row = y * w;
            for x in min_x..=max_x {
                let dx = (x as f32 + 0.5 - sx) * inv_r;
                let r2 = dx * dx + dy * dy;
                if r2 > 1.0 {
                    continue;
                }
                let idx = row + x;
                if z > depth_buf[idx] + depth_slop {
                    continue;
                }
                let r = r2.sqrt();
                let dst = &mut color_buf[idx];
                match ev.kind.as_str() {
                    "ring" => {
                        let band = (1.0 - ((r - 0.80).abs() / 0.16)).clamp(0.0, 1.0);
                        let glow = band * band * fade * 2.8;
                        dst[0] += (base_col[0] + 0.25) * glow;
                        dst[1] += (base_col[1] + 0.20) * glow;
                        dst[2] += (base_col[2] + 0.15) * glow;
                    }
                    "smoke" | "dust" => {
                        let puff = (1.0 - r).powf(1.6) * fade * 0.42;
                        dst[0] = dst[0] * (1.0 - puff) + base_col[0] * 0.65 * puff;
                        dst[1] = dst[1] * (1.0 - puff) + base_col[1] * 0.65 * puff;
                        dst[2] = dst[2] * (1.0 - puff) + base_col[2] * 0.65 * puff;
                    }
                    "explosion" => {
                        let core = (1.0 - r).powf(2.4) * fade;
                        let hot = (1.0 - (r * 1.9).min(1.0)).powi(2) * fade;
                        let n_turb = value_noise_2d(dx * 5.0 + ev.position[0], dy * 5.0 + ev.position[2]);
                        let flame = core * (0.75 + 0.55 * n_turb) * 3.4;
                        dst[0] += base_col[0] * flame + hot * 2.6;
                        dst[1] += base_col[1] * flame + hot * 2.1;
                        dst[2] += base_col[2] * flame + hot * 1.1;
                    }
                    _ => {
                        // "sparks" | "hit"
                        let ang = dy.atan2(dx);
                        let rays = ((ang * 7.0).cos() * 0.5 + 0.5).powi(3);
                        let star = (1.0 - r).powf(2.0) * (0.55 + 0.85 * rays) * fade * 3.2;
                        dst[0] += (base_col[0] + 0.3) * star;
                        dst[1] += (base_col[1] + 0.3) * star;
                        dst[2] += (base_col[2] + 0.2) * star;
                    }
                }
            }
        }
    }
}

/// Draw glowing tapered motion trails for entities whose prefab declares `trail: "#rrggbb"`.
fn draw_entity_trails(
    trails: &[vsdbox_sim::EntityTrail],
    cam: &CameraBasis,
    w: usize,
    h: usize,
    color_buf: &mut [[f32; 3]],
    depth_buf: &[f32],
) {
    let wf = w as f32;
    let hf = h as f32;

    for tr in trails {
        let n = tr.points.len();
        if n < 2 {
            continue;
        }
        let col = [
            tr.color[0].clamp(0.0, 1.0).powf(2.2),
            tr.color[1].clamp(0.0, 1.0).powf(2.2),
            tr.color[2].clamp(0.0, 1.0).powf(2.2),
        ];
        for seg in 0..(n - 1) {
            let a = V3(tr.points[seg][0], tr.points[seg][1], tr.points[seg][2]);
            let b = V3(
                tr.points[seg + 1][0],
                tr.points[seg + 1][1],
                tr.points[seg + 1][2],
            );
            for sub in 0..3 {
                let st = sub as f32 / 3.0;
                let wp = V3(
                    a.0 + (b.0 - a.0) * st,
                    a.1 + (b.1 - a.1) * st,
                    a.2 + (b.2 - a.2) * st,
                );
                let cp = cam.world_to_cam(wp);
                if cp.2 < 0.2 {
                    continue;
                }
                let (sx, sy, z) = cam.project(cp, wf, hf);
                let frac = (seg as f32 + st) / ((n - 1) as f32);
                let world_r = 0.08 + 0.16 * frac;
                let px_r = if let Some(half_h) = cam.ortho_half_h {
                    (world_r / half_h) * (hf * 0.5)
                } else {
                    (world_r / (z * cam.tan_half_fov)) * (hf * 0.5)
                }
                .clamp(1.5, 18.0);
                let min_x = (sx - px_r).floor().max(0.0) as usize;
                let max_x = (sx + px_r).ceil().min((w - 1) as f32) as usize;
                let min_y = (sy - px_r).floor().max(0.0) as usize;
                let max_y = (sy + px_r).ceil().min((h - 1) as f32) as usize;
                let inv_r = 1.0 / px_r;
                let intensity = (0.35 + 1.45 * frac * frac) * 0.65;
                for y in min_y..=max_y {
                    let dy = (y as f32 + 0.5 - sy) * inv_r;
                    let row = y * w;
                    for x in min_x..=max_x {
                        let dx = (x as f32 + 0.5 - sx) * inv_r;
                        let r2 = dx * dx + dy * dy;
                        if r2 > 1.0 {
                            continue;
                        }
                        let idx = row + x;
                        if z > depth_buf[idx] + 0.35 {
                            continue;
                        }
                        let fall = (1.0 - r2).powi(2) * intensity;
                        let dst = &mut color_buf[idx];
                        dst[0] += col[0] * fall;
                        dst[1] += col[1] * fall;
                        dst[2] += col[2] * fall;
                    }
                }
            }
        }
    }
}

/// Draw world-projected rising floating combat/score labels onto the tone-mapped RGBA framebuffer.
fn draw_floating_texts(
    texts: &[vsdbox_sim::FloatingTextEvent],
    cam: &CameraBasis,
    w: usize,
    h: usize,
    rgba: &mut [u8],
) {
    let wf = w as f32;
    let hf = h as f32;
    let scale = if w >= 640 { 2 } else { 1 };

    for ft in texts {
        let rise = ft.age_secs * 1.45;
        let wp = V3(ft.position[0], ft.position[1] + rise, ft.position[2]);
        let cp = cam.world_to_cam(wp);
        if cp.2 < 0.25 {
            continue;
        }
        let (sx, sy, _) = cam.project(cp, wf, hf);
        let alpha = (1.0 - (ft.age_secs / 1.15).powi(2)).clamp(0.0, 1.0);
        hud::draw_centered_floating_label(
            rgba,
            w,
            h,
            sx.round() as i32,
            sy.round() as i32,
            &ft.text,
            scale,
            ft.color,
            alpha,
        );
    }
}

/// Draw world-projected floating 3D healthbars onto the tone-mapped RGBA framebuffer.
fn draw_healthbars(
    bars: &[vsdbox_sim::HealthbarSnapshot],
    cam: &CameraBasis,
    w: usize,
    h: usize,
    rgba: &mut [u8],
) {
    let wf = w as f32;
    let hf = h as f32;
    let bar_w = if w >= 640 { 64 } else { 44 };
    let bar_h = if w >= 640 { 8 } else { 6 };

    for hb in bars {
        if hb.max <= 0.0 {
            continue;
        }
        let wp = V3(hb.position[0], hb.position[1] + hb.y_offset, hb.position[2]);
        let cp = cam.world_to_cam(wp);
        if cp.2 < 0.25 {
            continue;
        }
        let (sx, sy, _) = cam.project(cp, wf, hf);
        let ratio = (hb.cur / hb.max).clamp(0.0, 1.0);
        hud::draw_world_healthbar(
            rgba,
            w,
            h,
            sx.round() as i32,
            sy.round() as i32,
            ratio,
            hb.color,
            bar_w,
            bar_h,
        );
    }
}

#[inline]
fn quat_from_euler_xyz_deg(rot_deg: [f32; 3]) -> [f32; 4] {
    let (sx, cx) = (rot_deg[0].to_radians() * 0.5).sin_cos();
    let (sy, cy) = (rot_deg[1].to_radians() * 0.5).sin_cos();
    let (sz, cz) = (rot_deg[2].to_radians() * 0.5).sin_cos();
    let qx = [sx, 0.0, 0.0, cx];
    let qy = [0.0, sy, 0.0, cy];
    let qz = [0.0, 0.0, sz, cz];
    quat_mul(quat_mul(qz, qy), qx)
}

fn eval_entity_rig_state(
    ent: &vsdbox_sim::EntitySnapshot,
    rig: &vsdbox_geom::rig::CharacterRig,
    t_secs: f32,
) -> (V3, [f32; 4], vsdbox_geom::rig::RigPose) {
    let has_weapon = !rig.config.weapon.eq_ignore_ascii_case("none") && !rig.config.weapon.is_empty();
    let action = ent.active_anim.as_ref().map(|(k, a)| (k.as_str(), *a));
    let pose = vsdbox_geom::rig::eval_rig_pose(
        ent.velocity,
        ent.is_grounded,
        t_secs,
        has_weapon,
        action,
    );
    let base_rot = if let Some(yaw) = ent.facing_yaw {
        let half = yaw * 0.5;
        [0.0, half.sin(), 0.0, half.cos()]
    } else {
        ent.rotation
    };
    let lean_q = quat_from_euler_xyz_deg([pose.root_lean_x_deg, 0.0, 0.0]);
    let root_rot = quat_mul(base_rot, lean_q);
    let root_pos = V3(ent.position[0], ent.position[1] + pose.root_bob_y, ent.position[2]);
    (root_pos, root_rot, pose)
}

fn rig_limb_world_transform(
    root_pos: V3,
    root_rot: [f32; 4],
    limb: &vsdbox_geom::rig::RigLimb,
    pose: &vsdbox_geom::rig::RigPose,
) -> (V3, [f32; 4]) {
    let lp = match limb.kind {
        vsdbox_geom::rig::LimbKind::Torso => pose.torso,
        vsdbox_geom::rig::LimbKind::Head => pose.head,
        vsdbox_geom::rig::LimbKind::LeftArm => pose.left_arm,
        vsdbox_geom::rig::LimbKind::RightArm => pose.right_arm,
        vsdbox_geom::rig::LimbKind::LeftLeg => pose.left_leg,
        vsdbox_geom::rig::LimbKind::RightLeg => pose.right_leg,
    };
    let local_p = V3(
        limb.pivot[0] + lp.offset[0],
        (limb.pivot[1] + lp.offset[1]) * pose.root_squash_y,
        limb.pivot[2] + lp.offset[2],
    );
    let world_p = root_pos.add(quat_rotate(root_rot, local_p));
    let limb_q = quat_from_euler_xyz_deg(lp.rot_deg);
    let world_rot = quat_mul(root_rot, limb_q);
    (world_p, world_rot)
}

/// Fast half-resolution separable Gaussian bloom pass for emissive neon & specular highlights.
fn apply_bloom(color_buf: &mut [[f32; 3]], w: usize, h: usize) {
    let bw = (w / 2).max(1);
    let bh = (h / 2).max(1);
    let mut bright = vec![[0.0f32; 3]; bw * bh];

    // 1. Downsample 2x2 and soft-threshold HDR bright pixels
    for y in 0..bh {
        let sy = (y * 2).min(h - 1);
        let sy1 = (sy + 1).min(h - 1);
        for x in 0..bw {
            let sx = (x * 2).min(w - 1);
            let sx1 = (sx + 1).min(w - 1);
            let c00 = color_buf[sy * w + sx];
            let c10 = color_buf[sy * w + sx1];
            let c01 = color_buf[sy1 * w + sx];
            let c11 = color_buf[sy1 * w + sx1];
            let avg = [
                (c00[0] + c10[0] + c01[0] + c11[0]) * 0.25,
                (c00[1] + c10[1] + c01[1] + c11[1]) * 0.25,
                (c00[2] + c10[2] + c01[2] + c11[2]) * 0.25,
            ];
            let lum = avg[0] * 0.2126 + avg[1] * 0.7152 + avg[2] * 0.0722;
            let peak = avg[0].max(avg[1]).max(avg[2]);
            let knee = (peak.max(lum) - 0.85).max(0.0);
            if knee > 0.0 {
                let scale = knee / (peak.max(0.001));
                bright[y * bw + x] = [avg[0] * scale, avg[1] * scale, avg[2] * scale];
            }
        }
    }

    // 2. Two iterations of separable box/tent blur (approximates wide smooth Gaussian halo)
    let mut tmp = vec![[0.0f32; 3]; bw * bh];
    for radius in [4i32, 7i32] {
        // Horizontal pass
        let inv = 1.0 / ((2 * radius + 1) as f32);
        for y in 0..bh {
            let row = y * bw;
            for x in 0..bw {
                let mut acc = [0.0f32; 3];
                for dx in -radius..=radius {
                    let xx = (x as i32 + dx).clamp(0, (bw - 1) as i32) as usize;
                    let c = bright[row + xx];
                    acc[0] += c[0];
                    acc[1] += c[1];
                    acc[2] += c[2];
                }
                tmp[row + x] = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
            }
        }
        // Vertical pass
        for y in 0..bh {
            for x in 0..bw {
                let mut acc = [0.0f32; 3];
                for dy in -radius..=radius {
                    let yy = (y as i32 + dy).clamp(0, (bh - 1) as i32) as usize;
                    let c = tmp[yy * bw + x];
                    acc[0] += c[0];
                    acc[1] += c[1];
                    acc[2] += c[2];
                }
                bright[y * bw + x] = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
            }
        }
    }

    // 3. Bilinear upsample and additive blend onto HDR framebuffer
    const BLOOM_INTENSITY: f32 = 0.62;
    for y in 0..h {
        let fy = (y as f32) * 0.5;
        let y0 = (fy.floor() as usize).min(bh - 1);
        let y1 = (y0 + 1).min(bh - 1);
        let ty = fy - y0 as f32;
        let row = y * w;
        for x in 0..w {
            let fx = (x as f32) * 0.5;
            let x0 = (fx.floor() as usize).min(bw - 1);
            let x1 = (x0 + 1).min(bw - 1);
            let tx = fx - x0 as f32;
            let c00 = bright[y0 * bw + x0];
            let c10 = bright[y0 * bw + x1];
            let c01 = bright[y1 * bw + x0];
            let c11 = bright[y1 * bw + x1];
            let top = lerp3(c00, c10, tx);
            let bot = lerp3(c01, c11, tx);
            let b = lerp3(top, bot, ty);
            let dst = &mut color_buf[row + x];
            dst[0] += b[0] * BLOOM_INTENSITY;
            dst[1] += b[1] * BLOOM_INTENSITY;
            dst[2] += b[2] * BLOOM_INTENSITY;
        }
    }
}

fn clip_tri_near(v0: ClipVert, v1: ClipVert, v2: ClipVert, z_near: f32) -> Vec<(ClipVert, ClipVert, ClipVert)> {
    let verts = [v0, v1, v2];
    let inside = [v0.cam.2 >= z_near, v1.cam.2 >= z_near, v2.cam.2 >= z_near];
    let count = inside.iter().filter(|&&b| b).count();
    match count {
        0 => vec![],
        3 => vec![(v0, v1, v2)],
        1 => {
            let idx = inside.iter().position(|&b| b).unwrap();
            let a = verts[idx];
            let b = verts[(idx + 1) % 3];
            let c = verts[(idx + 2) % 3];
            let ab = intersect_near(a, b, z_near);
            let ac = intersect_near(a, c, z_near);
            vec![(a, ab, ac)]
        }
        2 => {
            let out_idx = inside.iter().position(|&b| !b).unwrap();
            let a = verts[(out_idx + 1) % 3];
            let b = verts[(out_idx + 2) % 3];
            let c = verts[out_idx];
            let ac = intersect_near(a, c, z_near);
            let bc = intersect_near(b, c, z_near);
            vec![(a, b, bc), (a, bc, ac)]
        }
        _ => unreachable!(),
    }
}

#[inline]
fn intersect_near(a: ClipVert, b: ClipVert, z_near: f32) -> ClipVert {
    let denom = b.cam.2 - a.cam.2;
    let t = if denom.abs() > 1e-6 {
        ((z_near - a.cam.2) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ClipVert {
        cam: V3(
            a.cam.0 + (b.cam.0 - a.cam.0) * t,
            a.cam.1 + (b.cam.1 - a.cam.1) * t,
            z_near,
        ),
        world: V3(
            a.world.0 + (b.world.0 - a.world.0) * t,
            a.world.1 + (b.world.1 - a.world.1) * t,
            a.world.2 + (b.world.2 - a.world.2) * t,
        ),
        normal: V3(
            a.normal.0 + (b.normal.0 - a.normal.0) * t,
            a.normal.1 + (b.normal.1 - a.normal.1) * t,
            a.normal.2 + (b.normal.2 - a.normal.2) * t,
        )
        .norm(),
        uv: [
            a.uv[0] + (b.uv[0] - a.uv[0]) * t,
            a.uv[1] + (b.uv[1] - a.uv[1]) * t,
        ],
    }
}

/// Draw subtle deterministic screen-space atmospheric weather particles onto the HDR buffer.
fn draw_weather_overlay(weather: &str, t_secs: f32, w: usize, h: usize, color_buf: &mut [[f32; 3]]) {
    let kind = weather.to_ascii_lowercase();
    if matches!(kind.as_str(), "auto" | "none" | "") {
        return;
    }
    let count = match kind.as_str() {
        "rain" => 90usize,
        "snow" => 75,
        "fireflies" => 36,
        "ash" => 60,
        _ => return,
    };
    let wf = w as f32;
    let hf = h as f32;
    for i in 0..count {
        let seed = (i as u32).wrapping_mul(2654435761);
        let rx = ((seed & 0xFFFF) as f32) / 65535.0;
        let ry = (((seed >> 16) & 0xFFFF) as f32) / 65535.0;
        match kind.as_str() {
            "rain" => {
                let px = ((rx + t_secs * 0.14).fract() * wf) as i32;
                let py = ((ry + t_secs * 1.35).fract() * hf) as i32;
                for s in 0..10i32 {
                    let x = px + s / 3;
                    let y = py + s;
                    if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                        let idx = (y as usize) * w + (x as usize);
                        color_buf[idx][0] += 0.22;
                        color_buf[idx][1] += 0.30;
                        color_buf[idx][2] += 0.42;
                    }
                }
            }
            "snow" => {
                let sway = (t_secs * 1.4 + rx * 12.0).sin() * 0.025;
                let px = ((rx + sway).rem_euclid(1.0) * wf) as i32;
                let py = ((ry + t_secs * 0.16).fract() * hf) as i32;
                for dy in -1..=1i32 {
                    for dx in -1..=1i32 {
                        let x = px + dx;
                        let y = py + dy;
                        if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                            let idx = (y as usize) * w + (x as usize);
                            color_buf[idx][0] += 0.55;
                            color_buf[idx][1] += 0.60;
                            color_buf[idx][2] += 0.68;
                        }
                    }
                }
            }
            "fireflies" => {
                let px = ((rx + (t_secs * 0.35 + ry * 9.0).sin() * 0.04).rem_euclid(1.0) * wf) as i32;
                let py = ((ry + (t_secs * 0.28 + rx * 7.0).cos() * 0.04).rem_euclid(1.0) * hf) as i32;
                let pulse = 0.5 + 0.5 * (t_secs * 4.5 + rx * 15.0).sin();
                let glow = 0.9 * pulse;
                for dy in -1..=1i32 {
                    for dx in -1..=1i32 {
                        let x = px + dx;
                        let y = py + dy;
                        if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                            let w_f = if dx == 0 && dy == 0 { 1.0 } else { 0.45 };
                            let idx = (y as usize) * w + (x as usize);
                            color_buf[idx][0] += glow * 1.2 * w_f;
                            color_buf[idx][1] += glow * 1.0 * w_f;
                            color_buf[idx][2] += glow * 0.25 * w_f;
                        }
                    }
                }
            }
            "ash" => {
                let px = ((rx + t_secs * 0.05 + (t_secs + ry * 8.0).sin() * 0.02).rem_euclid(1.0) * wf) as i32;
                let py = ((ry - t_secs * 0.09).rem_euclid(1.0) * hf) as i32;
                if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                    let idx = (py as usize) * w + (px as usize);
                    color_buf[idx][0] += 0.95;
                    color_buf[idx][1] += 0.35;
                    color_buf[idx][2] += 0.10;
                }
            }
            _ => {}
        }
    }
}

// ============================================================================
// Deterministic Procedural Hash & 2D Value Noise
// ============================================================================

#[inline]
fn hash2i(x: i32, y: i32) -> f32 {
    let mut n = (x.wrapping_mul(374761393))
        .wrapping_add(y.wrapping_mul(668265263)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    n ^= n >> 16;
    (n as f32) / (u32::MAX as f32)
}

#[inline]
fn hash3i(x: i32, y: i32, z: i32) -> f32 {
    let mut n = (x.wrapping_mul(374761393))
        .wrapping_add(y.wrapping_mul(668265263))
        .wrapping_add(z.wrapping_mul(2147483647)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    n ^= n >> 16;
    (n as f32) / (u32::MAX as f32)
}

#[inline]
fn value_noise_2d(x: f32, y: f32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash2i(ix, iy);
    let b = hash2i(ix + 1, iy);
    let c = hash2i(ix, iy + 1);
    let d = hash2i(ix + 1, iy + 1);
    let top = a + (b - a) * ux;
    let bot = c + (d - c) * ux;
    top + (bot - top) * uy
}

#[inline]
fn edge_fn(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (px - ax) * (by - ay) - (py - ay) * (bx - ax)
}

#[inline]
fn arr_to_v3(a: [f32; 3]) -> V3 {
    V3(a[0], a[1], a[2])
}

#[inline]
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
fn aces_to_u8(x: f32) -> u8 {
    let x = x.max(0.0);
    let mapped = (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14);
    let gamma = mapped.clamp(0.0, 1.0).powf(1.0 / 2.2);
    (gamma * 255.0).round() as u8
}
