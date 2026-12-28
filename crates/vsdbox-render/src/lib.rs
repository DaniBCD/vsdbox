pub mod hud;

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use vsdbox_dsl::ir::{CameraConfig, CompiledGame, WorldSpace};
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

    fn rasterize_mesh(&mut self, mesh: &GeomMesh, pos: V3, rot: [f32; 4]) {
        for (ti, &[i0, i1, i2]) in mesh.triangles.iter().enumerate() {
            let m = mesh.tri_material(ti);
            if m.opacity < 0.85 {
                continue;
            }
            let p0 = quat_rotate(rot, arr_to_v3(mesh.positions[i0 as usize])).add(pos);
            let p1 = quat_rotate(rot, arr_to_v3(mesh.positions[i1 as usize])).add(pos);
            let p2 = quat_rotate(rot, arr_to_v3(mesh.positions[i2 as usize])).add(pos);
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
        };
    }
    CameraConfig {
        name: "default".to_string(),
        at: vsdbox_abi::Vec3::new(18.0, 14.0, 18.0),
        look: vsdbox_abi::Vec3::new(0.0, 1.0, 0.0),
        fov: 55.0,
        ortho: None,
        follow: None,
    }
}

/// Apply optional `follow: <entity>` tracking offset from a `SceneSnapshot` to a `CameraConfig`.
pub fn apply_camera_follow(cam_cfg: &CameraConfig, snapshot: &SceneSnapshot) -> CameraConfig {
    let mut resolved = cam_cfg.clone();
    if let Some(eid) = cam_cfg.follow {
        if let Some(ent) = snapshot.entities.iter().find(|e| e.entity_id == eid) {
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
            pattern: SurfacePattern::Solid,
            pattern_scale: 1.0,
        });
        m
    });

    // 2. Collect point lights (explicit `light` blocks + auto-harvested bright emissive entities)
    let mut point_lights: Vec<PointLight> = Vec::with_capacity(game.lights.len() + 10);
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
    // Auto-extract compact dynamic emissive lights (cores, plasma bolts, drones) so they light nearby wet surfaces
    let mut auto_lights = 0usize;
    for ent in &snapshot.entities {
        if auto_lights >= 10 {
            break;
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

    // 3. Build directional shadow map centered near camera focus
    let focus = cam.eye.add(cam.forward.mul(22.0));
    let mut shadow_map = ShadowMap::new(focus, sky.sun_dir, 48.0);
    for ent in &snapshot.entities {
        if ent.is_trigger {
            continue;
        }
        let mesh_opt = match &ent.part_name {
            Some(name) => game.parts.get(name),
            None if ent.is_player => fallback_player_mesh.as_ref(),
            None => None,
        };
        let Some(mesh) = mesh_opt else { continue };
        let pos = V3(ent.position[0], ent.position[1], ent.position[2]);
        shadow_map.rasterize_mesh(mesh, pos, ent.rotation);
    }

    // 4. Render opaque pass first, then transparent/trigger pass (per-triangle material support!)
    for transparent_pass in [false, true] {
        for ent in &snapshot.entities {
            let mesh_opt = match &ent.part_name {
                Some(name) => game.parts.get(name),
                None if ent.is_player => fallback_player_mesh.as_ref(),
                None => None,
            };
            let Some(mesh) = mesh_opt else { continue };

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

            let pos = V3(ent.position[0], ent.position[1], ent.position[2]);
            let rot = ent.rotation;

            rasterize_mesh(
                mesh,
                pos,
                rot,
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
    if opts.show_hud {
        hud::draw_hud_overlay(&mut rgba, w, h, game, snapshot);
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

#[derive(Clone, Copy)]
struct ClipVert {
    cam: V3,
    world: V3,
}

#[allow(clippy::too_many_arguments)]
fn rasterize_mesh(
    mesh: &GeomMesh,
    pos: V3,
    rot: [f32; 4],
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

    for (ti, &[i0, i1, i2]) in mesh.triangles.iter().enumerate() {
        let mat = mesh.tri_material(ti);
        let tri_transparent = mat.opacity < 0.99 || is_trigger;
        if tri_transparent != transparent_pass {
            continue;
        }

        let p0 = quat_rotate(rot, arr_to_v3(mesh.positions[i0 as usize])).add(pos);
        let p1 = quat_rotate(rot, arr_to_v3(mesh.positions[i1 as usize])).add(pos);
        let p2 = quat_rotate(rot, arr_to_v3(mesh.positions[i2 as usize])).add(pos);

        let e1 = p1.sub(p0);
        let e2 = p2.sub(p0);
        let raw_n = e1.cross(e2);
        let n_len = raw_n.len();
        if n_len < 1e-6 {
            continue;
        }
        let mut normal = raw_n.mul(1.0 / n_len);
        let ortho_view_dir = cam.ortho_half_h.map(|_| cam.forward.mul(-1.0));
        let center_view = if let Some(ovd) = ortho_view_dir {
            ovd
        } else {
            let center = p0.add(p1).add(p2).mul(1.0 / 3.0);
            cam.eye.sub(center).norm()
        };
        if normal.dot(center_view) <= 0.0 {
            if transparent_pass {
                normal = normal.mul(-1.0);
            } else {
                continue;
            }
        }

        let v0 = ClipVert {
            cam: cam.world_to_cam(p0),
            world: p0,
        };
        let v1 = ClipVert {
            cam: cam.world_to_cam(p1),
            world: p1,
        };
        let v2 = ClipVert {
            cam: cam.world_to_cam(p2),
            world: p2,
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
                normal,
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

/// Evaluate triplanar procedural PBR surface detail at a world-space point.
/// Returns `(linear_base_rgb, roughness, emissive_rgb)`.
#[inline]
fn eval_procedural_material(
    wp: V3,
    n: V3,
    mat: &Material,
) -> ([f32; 3], f32, [f32; 3]) {
    let base_lin = [
        mat.color[0].clamp(0.0, 1.0).powf(2.2),
        mat.color[1].clamp(0.0, 1.0).powf(2.2),
        mat.color[2].clamp(0.0, 1.0).powf(2.2),
    ];
    let scale = mat.pattern_scale.max(0.05);

    // Choose dominant triplanar 2D UV coordinates (u, v)
    let ax = n.0.abs();
    let ay = n.1.abs();
    let az = n.2.abs();
    let (u, v) = if ay >= ax && ay >= az {
        (wp.0 * scale, wp.2 * scale)
    } else if ax >= az {
        (wp.2 * scale, wp.1 * scale)
    } else {
        (wp.0 * scale, wp.1 * scale)
    };

    let mut col = base_lin;
    let mut rough = mat.roughness.clamp(0.05, 0.99);
    let mut emissive = [
        base_lin[0] * mat.emissive * 2.4,
        base_lin[1] * mat.emissive * 2.4,
        base_lin[2] * mat.emissive * 2.4,
    ];

    match mat.pattern {
        SurfacePattern::Solid => {}
        SurfacePattern::Asphalt => {
            // Coarse road aggregate + wet specular rain streaks
            let g1 = value_noise_2d(u * 4.5, v * 4.5);
            let g2 = value_noise_2d(u * 14.0, v * 14.0);
            let puddle = value_noise_2d(u * 0.35, v * 0.25);
            let grain = 0.78 + 0.28 * g1 + 0.14 * g2;
            for ch in 0..3 {
                col[ch] *= grain;
            }
            // Wet patches become darker and mirror-glossy to catch neon reflections!
            if puddle > 0.56 {
                let wet = ((puddle - 0.56) / 0.44).clamp(0.0, 1.0);
                for ch in 0..3 {
                    col[ch] *= 1.0 - 0.38 * wet;
                }
                rough = rough * (1.0 - wet) + 0.10 * wet;
            } else {
                rough = (rough + 0.18 * (g2 - 0.5)).clamp(0.18, 0.92);
            }
        }
        SurfacePattern::Grid => {
            let fx = (u * 0.5).rem_euclid(1.0);
            let fy = (v * 0.5).rem_euclid(1.0);
            let d = fx.min(1.0 - fx).min(fy.min(1.0 - fy));
            if d < 0.032 {
                // Crisp glowing/metallic panel grid line
                for ch in 0..3 {
                    col[ch] = col[ch] * 1.45 + 0.04;
                    emissive[ch] += (base_lin[ch] * 0.8 + 0.06) * 0.85;
                }
                rough = 0.20;
            } else if d < 0.07 {
                for ch in 0..3 {
                    col[ch] *= 0.72;
                }
            }
        }
        SurfacePattern::Windows => {
            // Illuminated skyscraper window facade on vertical walls; concrete roof on top
            if ay < 0.55 {
                let cell_x = (u * 0.42).floor() as i32;
                let cell_y = (v * 0.30).floor() as i32;
                let fx = (u * 0.42).rem_euclid(1.0);
                let fy = (v * 0.30).rem_euclid(1.0);
                let in_pane = fx > 0.16 && fx < 0.84 && fy > 0.22 && fy < 0.78;
                if in_pane {
                    let h = hash2i(cell_x, cell_y);
                    if h > 0.64 {
                        // Lit cyberpunk office/apartment window (cyan, warm amber, or rose)
                        let tint = if h > 0.90 {
                            [1.15, 0.28, 0.68] // neon magenta
                        } else if h > 0.77 {
                            [0.24, 0.88, 1.25] // cool cyan
                        } else {
                            [1.20, 0.82, 0.38] // warm amber
                        };
                        let strength = 0.65 + (h - 0.64) * 2.4;
                        for ch in 0..3 {
                            col[ch] = tint[ch] * 0.35;
                            emissive[ch] += tint[ch] * strength;
                        }
                        rough = 0.14;
                    } else {
                        // Dark reflective skyscraper glass
                        for ch in 0..3 {
                            col[ch] *= 0.55;
                        }
                        rough = 0.14;
                    }
                } else {
                    // Structural concrete/titanium mullion frame
                    for ch in 0..3 {
                        col[ch] *= 0.85;
                    }
                    rough = 0.65;
                }
            } else {
                // Dark concrete rooftop
                let nval = value_noise_2d(u * 0.8, v * 0.8);
                for ch in 0..3 {
                    col[ch] *= 0.75 + 0.25 * nval;
                }
                rough = 0.75;
            }
        }
        SurfacePattern::BrushedMetal => {
            let streak = value_noise_2d(u * 1.6, v * 22.0);
            let seam_x = (u * 0.45).rem_euclid(1.0);
            let seam_y = (v * 0.45).rem_euclid(1.0);
            let seam = seam_x < 0.025 || seam_y < 0.025;
            let mul = if seam { 0.58 } else { 0.86 + 0.24 * streak };
            for ch in 0..3 {
                col[ch] *= mul;
            }
            rough = (rough + (streak - 0.5) * 0.14).clamp(0.10, 0.75);
        }
        SurfacePattern::Carbon => {
            let cx = (u * 10.0).floor() as i32;
            let cy = (v * 10.0).floor() as i32;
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
        }
        SurfacePattern::Hex => {
            // Hexagonal honeycomb tech plating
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
            } else {
                let bevel = (1.0 - (d / 0.44).powi(4)) * 0.18 + 0.92;
                for ch in 0..3 {
                    col[ch] *= bevel;
                }
            }
        }
    }

    (col, rough, emissive)
}

#[allow(clippy::too_many_arguments)]
fn rasterize_screen_tri_pbr(
    s0: (f32, f32, f32),
    s1: (f32, f32, f32),
    s2: (f32, f32, f32),
    wp0: V3,
    wp1: V3,
    wp2: V3,
    normal: V3,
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

    // Pre-divide world positions by z for perspective-correct interpolation
    let w0_z = wp0.mul(inv_z0);
    let w1_z = wp1.mul(inv_z1);
    let w2_z = wp2.mul(inv_z2);

    let ndotl = normal.dot(sky.sun_dir).max(0.0);
    let hemi_t = normal.1 * 0.5 + 0.5;
    let ambient = lerp3(sky.ambient_ground, sky.ambient_sky, hemi_t);
    let metallic = mat.metallic.clamp(0.0, 1.0);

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

            let (z, wp) = if ortho_view_dir.is_some() {
                let z = b0 * s0.2 + b1 * s1.2 + b2 * s2.2;
                let wp = V3(
                    b0 * wp0.0 + b1 * wp1.0 + b2 * wp2.0,
                    b0 * wp0.1 + b1 * wp1.1 + b2 * wp2.1,
                    b0 * wp0.2 + b1 * wp1.2 + b2 * wp2.2,
                );
                (z, wp)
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
                (z, wp)
            };

            let idx = row + x;
            if z >= depth_buf[idx] {
                continue;
            }

            let (base, rough, emissive) = eval_procedural_material(wp, normal, mat);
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

            // Shadowed directional key light + PBR Schlick-Fresnel specular
            let shadow = if ndotl > 0.0 && !transparent {
                shadow_map.sample_pcf(wp, normal, ndotl)
            } else {
                1.0
            };
            let half_v = sky.sun_dir.add(view_dir).norm();
            let ndoth = normal.dot(half_v).max(0.0);
            let ndotv = normal.dot(view_dir).max(0.001);
            let shininess = ((1.0 - rough) * (1.0 - rough) * 110.0).max(4.0);
            let spec_norm = (shininess + 8.0) * 0.04;
            let spec_sun = ndoth.powf(shininess) * spec_norm * (1.0 - rough * 0.65) * shadow;

            // Environment Fresnel sky reflection (huge boost on wet asphalt & metallic hulls)
            let fresnel = (1.0 - ndotv).powi(5);
            let refl_dir = normal.mul(2.0 * ndotv).sub(view_dir);
            let env_col = if refl_dir.1 >= 0.0 {
                lerp3(sky.horizon, sky.zenith, refl_dir.1.clamp(0.0, 1.0).powf(0.6))
            } else {
                sky.ground
            };
            let env_strength = (1.0 - rough) * (1.0 - rough) * (0.14 + 0.55 * metallic + 0.45 * fresnel);

            let mut col = [0.0f32; 3];
            for ch in 0..3 {
                let f0 = 0.04 * (1.0 - metallic) + base[ch] * metallic;
                let fres_ch = f0 + (1.0 - f0) * fresnel;
                let diff = base[ch]
                    * (1.0 - metallic * 0.72)
                    * (ambient[ch] + sky.sun_color[ch] * ndotl * 1.15 * shadow);
                let spec = sky.sun_color[ch] * fres_ch * spec_sun;
                let env_refl = env_col[ch] * (0.35 + 0.65 * fres_ch) * env_strength;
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
                    col[ch] += lc * (base[ch] * (1.0 - metallic * 0.65) * l_ndotl * 0.85 + f0 * l_spec * 1.6);
                }
            }

            // Atmospheric distance + subtle height fog (emissives cut slightly through fog)
            let fog_t = (1.0 - (-dist * sky.fog_density).exp()).clamp(0.0, 0.72);
            let em_cut = (1.0 - mat.emissive * 0.45).clamp(0.35, 1.0);
            let shaded = lerp3(col, sky.fog_color, fog_t * em_cut);

            if transparent {
                let bg = color_buf[idx];
                color_buf[idx] = [
                    bg[0] * (1.0 - alpha) + shaded[0] * alpha,
                    bg[1] * (1.0 - alpha) + shaded[1] * alpha,
                    bg[2] * (1.0 - alpha) + shaded[2] * alpha,
                ];
            } else {
                depth_buf[idx] = z;
                color_buf[idx] = shaded;
            }
        }
    }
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
