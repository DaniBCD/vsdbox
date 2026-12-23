use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use vsdbox_dsl::ir::{CameraConfig, CompiledGame};
use vsdbox_geom::{GeomMesh, Material};
use vsdbox_sim::SceneSnapshot;

#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    pub width: u32,
    pub height: u32,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            width: 800,
            height: 450,
        }
    }
}

#[derive(Clone, Copy)]
struct V3(f32, f32, f32);

impl V3 {
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
    fn sub(self, o: Self) -> Self {
        Self(self.0 - o.0, self.1 - o.1, self.2 - o.2)
    }
    fn mul(self, s: f32) -> Self {
        Self(self.0 * s, self.1 * s, self.2 * s)
    }
    fn dot(self, o: Self) -> f32 {
        self.0 * o.0 + self.1 * o.1 + self.2 * o.2
    }
    fn cross(self, o: Self) -> Self {
        Self(
            self.1 * o.2 - self.2 * o.1,
            self.2 * o.0 - self.0 * o.2,
            self.0 * o.1 - self.1 * o.0,
        )
    }
    fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    fn norm(self) -> Self {
        let l = self.len();
        if l > 1e-6 {
            self.mul(1.0 / l)
        } else {
            Self(0.0, 1.0, 0.0)
        }
    }
}

/// Rotate vector `v` by unit quaternion `q = [x, y, z, w]`.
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
        Self {
            eye,
            right,
            up,
            forward,
            tan_half_fov,
            aspect,
        }
    }

    fn world_to_cam(&self, p: V3) -> V3 {
        let rel = p.sub(self.eye);
        V3(rel.dot(self.right), rel.dot(self.up), rel.dot(self.forward))
    }

    fn project(&self, cam_p: V3, w: f32, h: f32) -> (f32, f32, f32) {
        let z = cam_p.2.max(0.05);
        let ndc_x = cam_p.0 / (z * self.tan_half_fov * self.aspect);
        let ndc_y = cam_p.1 / (z * self.tan_half_fov);
        let sx = (ndc_x * 0.5 + 0.5) * w;
        let sy = (0.5 - ndc_y * 0.5) * h;
        (sx, sy, z)
    }
}

struct SkyColors {
    zenith: [f32; 3],
    horizon: [f32; 3],
    ground: [f32; 3],
    sun_dir: V3,
    sun_color: [f32; 3],
    ambient_sky: [f32; 3],
    ambient_ground: [f32; 3],
}

fn sky_preset(name: &str) -> SkyColors {
    match name {
        "sunset" => SkyColors {
            zenith: [0.16, 0.19, 0.42],
            horizon: [0.95, 0.48, 0.25],
            ground: [0.18, 0.14, 0.16],
            sun_dir: V3(0.65, 0.35, 0.67).norm(),
            sun_color: [1.0, 0.72, 0.45],
            ambient_sky: [0.45, 0.30, 0.35],
            ambient_ground: [0.18, 0.13, 0.14],
        },
        "night" => SkyColors {
            zenith: [0.02, 0.04, 0.10],
            horizon: [0.07, 0.11, 0.22],
            ground: [0.03, 0.04, 0.06],
            sun_dir: V3(-0.4, 0.75, 0.5).norm(),
            sun_color: [0.55, 0.68, 0.95],
            ambient_sky: [0.12, 0.16, 0.28],
            ambient_ground: [0.05, 0.06, 0.08],
        },
        "studio" => SkyColors {
            zenith: [0.22, 0.26, 0.32],
            horizon: [0.36, 0.40, 0.46],
            ground: [0.18, 0.20, 0.24],
            sun_dir: V3(0.45, 0.82, 0.35).norm(),
            sun_color: [1.0, 0.98, 0.95],
            ambient_sky: [0.42, 0.45, 0.50],
            ambient_ground: [0.22, 0.24, 0.27],
        },
        _ => SkyColors {
            // "day"
            zenith: [0.20, 0.48, 0.88],
            horizon: [0.72, 0.86, 0.98],
            ground: [0.28, 0.34, 0.36],
            sun_dir: V3(0.50, 0.78, 0.38).norm(),
            sun_color: [1.05, 1.0, 0.92],
            ambient_sky: [0.36, 0.48, 0.62],
            ambient_ground: [0.22, 0.22, 0.20],
        },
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
    CameraConfig {
        name: "default".to_string(),
        at: vsdbox_abi::Vec3::new(18.0, 14.0, 18.0),
        look: vsdbox_abi::Vec3::new(0.0, 1.0, 0.0),
        fov: 55.0,
    }
}

/// Render a `SceneSnapshot` to an RGBA8 framebuffer (zero GPU dependencies, deterministic CPU rasterizer).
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

    let cam = CameraBasis::from_config(cam_cfg, opts.width, opts.height);
    let sky = sky_preset(&snapshot.sky);

    // 1. Fill procedural sky gradient
    for y in 0..h {
        let ndc_y = 1.0 - 2.0 * ((y as f32 + 0.5) / h as f32);
        let ray_y = (cam.forward.1 + cam.up.1 * ndc_y * cam.tan_half_fov).clamp(-1.0, 1.0);
        let col = if ray_y >= 0.0 {
            let t = ray_y.powf(0.6);
            lerp3(sky.horizon, sky.zenith, t)
        } else {
            let t = (-ray_y).powf(0.5);
            lerp3(sky.horizon, sky.ground, t)
        };
        let row = y * w;
        for x in 0..w {
            color_buf[row + x] = col;
        }
    }

    // Optional player proxy mesh for third-person / overview renders
    let player_mesh = game.player.as_ref().map(|pl| {
        let mut m = GeomMesh::make_cylinder(pl.radius, pl.height, 14);
        m.material = Material {
            color: [0.18, 0.82, 0.78],
            metallic: 0.1,
            roughness: 0.45,
            emissive: 0.15,
            opacity: 1.0,
        };
        m
    });

    // 2. Render opaque pass first, then transparent/trigger pass
    for transparent_pass in [false, true] {
        for ent in &snapshot.entities {
            let mesh_opt = match &ent.part_name {
                Some(name) => game.parts.get(name),
                None if ent.is_player => player_mesh.as_ref(),
                None => None,
            };
            let Some(mesh) = mesh_opt else {
                continue;
            };
            let is_transparent = mesh.material.opacity < 0.99 || ent.is_trigger;
            if is_transparent != transparent_pass {
                continue;
            }
            let pos = V3(ent.position[0], ent.position[1], ent.position[2]);
            let rot = ent.rotation;
            let mat = &mesh.material;
            let alpha = if ent.is_trigger {
                mat.opacity.min(0.45)
            } else {
                mat.opacity
            };

            rasterize_mesh(
                mesh,
                pos,
                rot,
                mat,
                alpha,
                transparent_pass,
                &cam,
                &sky,
                w,
                h,
                &mut color_buf,
                &mut depth_buf,
            );
        }
    }

    // 3. ACES-style tone mapping + sRGB gamma encoding
    let mut rgba = Vec::with_capacity(w * h * 4);
    for c in color_buf {
        let r = aces_to_u8(c[0]);
        let g = aces_to_u8(c[1]);
        let b = aces_to_u8(c[2]);
        rgba.push(r);
        rgba.push(g);
        rgba.push(b);
        rgba.push(255);
    }
    rgba
}

/// Render a `SceneSnapshot` directly to a PNG file on disk.
pub fn render_snapshot_to_png(
    game: &CompiledGame,
    snapshot: &SceneSnapshot,
    cam_cfg: &CameraConfig,
    opts: RenderOptions,
    out_path: &Path,
) -> Result<(), String> {
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("failed to create dir: {}", e))?;
        }
    }
    let rgba = render_snapshot_rgba(game, snapshot, cam_cfg, opts);
    let file = File::create(out_path).map_err(|e| format!("failed to create '{}': {}", out_path.display(), e))?;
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
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn rasterize_mesh(
    mesh: &GeomMesh,
    pos: V3,
    rot: [f32; 4],
    mat: &Material,
    alpha: f32,
    transparent: bool,
    cam: &CameraBasis,
    sky: &SkyColors,
    w: usize,
    h: usize,
    color_buf: &mut [[f32; 3]],
    depth_buf: &mut [f32],
) {
    let wf = w as f32;
    let hf = h as f32;
    const Z_NEAR: f32 = 0.15;

    for &[i0, i1, i2] in &mesh.triangles {
        let p0 = quat_rotate(rot, arr_to_v3(mesh.positions[i0 as usize])).add(pos);
        let p1 = quat_rotate(rot, arr_to_v3(mesh.positions[i1 as usize])).add(pos);
        let p2 = quat_rotate(rot, arr_to_v3(mesh.positions[i2 as usize])).add(pos);

        // World normal & backface culling (skip backface cull on transparent triggers)
        let e1 = p1.sub(p0);
        let e2 = p2.sub(p0);
        let raw_n = e1.cross(e2);
        let n_len = raw_n.len();
        if n_len < 1e-6 {
            continue;
        }
        let mut normal = raw_n.mul(1.0 / n_len);
        let center = p0.add(p1).add(p2).mul(1.0 / 3.0);
        let view_dir = cam.eye.sub(center).norm();
        if normal.dot(view_dir) <= 0.0 {
            if transparent {
                normal = normal.mul(-1.0);
            } else {
                continue;
            }
        }

        let c0 = cam.world_to_cam(p0);
        let c1 = cam.world_to_cam(p1);
        let c2 = cam.world_to_cam(p2);

        // Clip against near plane Z = Z_NEAR (produces 0, 1, or 2 triangles)
        let clipped = clip_tri_near(c0, c1, c2, Z_NEAR);
        if clipped.is_empty() {
            continue;
        }

        // Shade face once (flat PBR-inspired lighting with distance fog)
        let shaded = shade_face(normal, view_dir, center.sub(cam.eye).len(), mat, sky);

        for (a, b, c) in clipped {
            let s0 = cam.project(a, wf, hf);
            let s1 = cam.project(b, wf, hf);
            let s2 = cam.project(c, wf, hf);

            rasterize_screen_tri(
                s0,
                s1,
                s2,
                shaded,
                alpha,
                transparent,
                w,
                h,
                color_buf,
                depth_buf,
            );
        }
    }
}

fn shade_face(normal: V3, view_dir: V3, dist: f32, mat: &Material, sky: &SkyColors) -> [f32; 3] {
    let ndotl = normal.dot(sky.sun_dir).max(0.0);
    let half_v = sky.sun_dir.add(view_dir).norm();
    let ndoth = normal.dot(half_v).max(0.0);
    let shininess = ((1.0 - mat.roughness.clamp(0.05, 0.99)) * 64.0).max(4.0);
    let spec_strength = (0.12 + 0.75 * mat.metallic) * (1.0 - mat.roughness * 0.7);
    let spec = ndoth.powf(shininess) * spec_strength;

    let hemi_t = normal.1 * 0.5 + 0.5;
    let ambient = lerp3(sky.ambient_ground, sky.ambient_sky, hemi_t);

    let mut out = [0.0f32; 3];
    for ch in 0..3 {
        let base = mat.color[ch].clamp(0.0, 1.0).powf(2.2);
        let diffuse = base * (1.0 - mat.metallic * 0.45) * (ambient[ch] + sky.sun_color[ch] * ndotl * 1.15);
        let spec_col = (1.0 - mat.metallic) + mat.metallic * base;
        let specular = sky.sun_color[ch] * spec_col * spec;
        let emissive = base * mat.emissive * 2.2;
        out[ch] = diffuse + specular + emissive;
    }

    // Gentle aerial perspective fog for depth readability without washing out colors
    let fog = (1.0 - (-dist * 0.002).exp()).clamp(0.0, 0.30);
    lerp3(out, sky.horizon, fog)
}

fn clip_tri_near(v0: V3, v1: V3, v2: V3, z_near: f32) -> Vec<(V3, V3, V3)> {
    let verts = [v0, v1, v2];
    let inside = [v0.2 >= z_near, v1.2 >= z_near, v2.2 >= z_near];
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

fn intersect_near(a: V3, b: V3, z_near: f32) -> V3 {
    let denom = b.2 - a.2;
    let t = if denom.abs() > 1e-6 {
        ((z_near - a.2) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    V3(
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        z_near,
    )
}

#[allow(clippy::too_many_arguments)]
fn rasterize_screen_tri(
    s0: (f32, f32, f32),
    s1: (f32, f32, f32),
    s2: (f32, f32, f32),
    col: [f32; 3],
    alpha: f32,
    transparent: bool,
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

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        let row = y * w;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let w0 = edge_fn(s1.0, s1.1, s2.0, s2.1, px, py) * inv_area;
            let w1 = edge_fn(s2.0, s2.1, s0.0, s0.1, px, py) * inv_area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let inv_z = w0 * inv_z0 + w1 * inv_z1 + w2 * inv_z2;
            if inv_z <= 0.0 {
                continue;
            }
            let z = 1.0 / inv_z;
            let idx = row + x;
            if z < depth_buf[idx] {
                if transparent {
                    let bg = color_buf[idx];
                    color_buf[idx] = [
                        bg[0] * (1.0 - alpha) + col[0] * alpha,
                        bg[1] * (1.0 - alpha) + col[1] * alpha,
                        bg[2] * (1.0 - alpha) + col[2] * alpha,
                    ];
                } else {
                    depth_buf[idx] = z;
                    color_buf[idx] = col;
                }
            }
        }
    }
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
