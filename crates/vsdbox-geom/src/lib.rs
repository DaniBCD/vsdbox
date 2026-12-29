pub mod csg;
pub mod glb;
pub mod rig;
pub mod skin;
pub mod texture;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f32::consts::PI;
use vsdbox_abi::GeomPartReport;

/// Procedural PBR surface texture pattern evaluated deterministically in both
/// `vsdbox-render` (triplanar per-pixel) and `vsdbox-client` (baked Bevy textures).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SurfacePattern {
    #[default]
    Solid,
    Asphalt,
    Grid,
    Windows,
    BrushedMetal,
    Carbon,
    Checker,
    Concrete,
    Hex,
    Brick,
    Wood,
    Grass,
    Water,
    Sand,
    Marble,
}

impl SurfacePattern {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "solid" | "none" => Some(Self::Solid),
            "asphalt" | "road" => Some(Self::Asphalt),
            "grid" | "cyber_grid" => Some(Self::Grid),
            "windows" | "skyline" | "building" => Some(Self::Windows),
            "metal" | "brushed" | "brushed_metal" | "titanium" => Some(Self::BrushedMetal),
            "carbon" | "carbon_fiber" => Some(Self::Carbon),
            "checker" | "checkered" => Some(Self::Checker),
            "concrete" | "stone" => Some(Self::Concrete),
            "hex" | "honeycomb" => Some(Self::Hex),
            "brick" | "bricks" | "masonry" => Some(Self::Brick),
            "wood" | "planks" | "timber" => Some(Self::Wood),
            "grass" | "turf" | "moss" => Some(Self::Grass),
            "water" | "ocean" | "sea" | "waves" => Some(Self::Water),
            "sand" | "desert" | "dune" => Some(Self::Sand),
            "marble" | "granite" => Some(Self::Marble),
            _ => None,
        }
    }
}

fn default_pattern_scale() -> f32 {
    1.0
}

fn default_smooth_angle() -> f32 {
    42.0
}

/// PBR material parameters matching the `.vsd` `mat(...)` pipe operation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub color: [f32; 3],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: f32,
    pub opacity: f32,
    #[serde(default)]
    pub clearcoat: f32,
    #[serde(default)]
    pub pattern: SurfacePattern,
    #[serde(default = "default_pattern_scale")]
    pub pattern_scale: f32,
    /// Optional index into `CompiledGame.textures` (populated by `mat(..., texture="...")` or `sprite(...)`).
    #[serde(default)]
    pub texture_id: Option<u16>,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            color: [0.8, 0.8, 0.8],
            metallic: 0.0,
            roughness: 0.5,
            emissive: 0.0,
            opacity: 1.0,
            clearcoat: 0.0,
            pattern: SurfacePattern::Solid,
            pattern_scale: 1.0,
            texture_id: None,
        }
    }
}

/// Axis-aligned bounding box in meters.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Aabb {
    pub fn empty() -> Self {
        Self {
            min: [f32::INFINITY; 3],
            max: [f32::NEG_INFINITY; 3],
        }
    }

    pub fn expand_point(&mut self, p: [f32; 3]) {
        for i in 0..3 {
            if p[i] < self.min[i] {
                self.min[i] = p[i];
            }
            if p[i] > self.max[i] {
                self.max[i] = p[i];
            }
        }
    }

    pub fn half_extents(&self) -> [f32; 3] {
        [
            (self.max[0] - self.min[0]) * 0.5,
            (self.max[1] - self.min[1]) * 0.5,
            (self.max[2] - self.min[2]) * 0.5,
        ]
    }

    pub fn center(&self) -> [f32; 3] {
        [
            (self.min[0] + self.max[0]) * 0.5,
            (self.min[1] + self.max[1]) * 0.5,
            (self.min[2] + self.max[2]) * 0.5,
        ]
    }

    /// Shortest Euclidean gap between two AABBs (0.0 if touching or overlapping).
    pub fn gap_to(&self, other: &Aabb) -> f32 {
        let mut sq = 0.0f32;
        for i in 0..3 {
            let d = if self.max[i] < other.min[i] {
                other.min[i] - self.max[i]
            } else if other.max[i] < self.min[i] {
                self.min[i] - other.max[i]
            } else {
                0.0
            };
            sq += d * d;
        }
        sq.sqrt()
    }

    /// Signed overlap depth (positive if overlapping on all 3 axes, 0 otherwise).
    pub fn overlap_depth(&self, other: &Aabb) -> f32 {
        let mut min_pen = f32::INFINITY;
        for i in 0..3 {
            let pen = self.max[i].min(other.max[i]) - self.min[i].max(other.min[i]);
            if pen <= 0.0 {
                return 0.0;
            }
            if pen < min_pen {
                min_pen = pen;
            }
        }
        min_pen
    }

    pub fn translated(&self, offset: [f32; 3]) -> Self {
        Self {
            min: [
                self.min[0] + offset[0],
                self.min[1] + offset[1],
                self.min[2] + offset[2],
            ],
            max: [
                self.max[0] + offset[0],
                self.max[1] + offset[1],
                self.max[2] + offset[2],
            ],
        }
    }
}

/// Procedural multi-material triangle mesh generated by the pipe-DSL.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeomMesh {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// Optional authored per-vertex normals (`len == positions.len()`, e.g. from `.glb`).
    #[serde(default)]
    pub normals: Vec<[f32; 3]>,
    /// Optional authored per-vertex UVs (`len == positions.len()`, e.g. from `.glb`).
    #[serde(default)]
    pub uvs: Vec<[f32; 2]>,
    /// Primary material (kept in sync with `materials[0]` for backwards compatibility).
    pub material: Material,
    /// Per-part material palette (each triangle indexes into this via `tri_materials`).
    #[serde(default)]
    pub materials: Vec<Material>,
    /// Material index per triangle (same length as `triangles`).
    #[serde(default)]
    pub tri_materials: Vec<u16>,
    /// Whether `mat(...)` has been explicitly applied to this mesh or its sub-parts.
    #[serde(default)]
    pub has_explicit_mat: bool,
    /// Auto-smooth crease angle threshold in degrees (faces within this angle share smooth vertex normals;
    /// `0.0` forces hard flat shading; default `42.0` keeps 90° box edges sharp while smoothing curves).
    #[serde(default = "default_smooth_angle")]
    pub smooth_angle_deg: f32,
    pub is_plane: bool,
    pub warnings: Vec<String>,
    /// Skeleton and clips from an animated `.glb`; `positions` hold the rest pose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin: Option<Box<skin::SkinData>>,
}

impl GeomMesh {
    fn from_raw(positions: Vec<[f32; 3]>, triangles: Vec<[u32; 3]>) -> Self {
        let mat = Material::default();
        let tri_materials = vec![0u16; triangles.len()];
        Self {
            positions,
            triangles,
            normals: Vec::new(),
            uvs: Vec::new(),
            material: mat.clone(),
            materials: vec![mat],
            tri_materials,
            has_explicit_mat: false,
            skin: None,
            smooth_angle_deg: default_smooth_angle(),
            is_plane: false,
            warnings: Vec::new(),
        }
    }

    /// Compute auto-smoothed per-triangle-corner normals (`len == triangles.len() * 3`).
    /// When authored per-vertex normals exist (e.g. imported from `.glb`), they are returned directly.
    /// Otherwise adjacent faces sharing a quantized vertex position are averaged when their angle is
    /// `<= smooth_angle_deg`, keeping hard 90° edges crisp while making curved surfaces silky smooth.
    pub fn compute_vertex_normals(&self) -> Vec<[f32; 3]> {
        if !self.normals.is_empty() && self.normals.len() == self.positions.len() {
            let mut out = Vec::with_capacity(self.triangles.len() * 3);
            for &[i0, i1, i2] in &self.triangles {
                for idx in [i0, i1, i2] {
                    let n = self.normals[idx as usize];
                    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    if len > 1e-8 {
                        out.push([n[0] / len, n[1] / len, n[2] / len]);
                    } else {
                        out.push([0.0, 1.0, 0.0]);
                    }
                }
            }
            return out;
        }
        let n_tris = self.triangles.len();
        let mut face_normals = Vec::with_capacity(n_tris);
        let mut face_areas = Vec::with_capacity(n_tris);

        for &[i0, i1, i2] in &self.triangles {
            let p0 = self.positions[i0 as usize];
            let p1 = self.positions[i1 as usize];
            let p2 = self.positions[i2 as usize];
            let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
            let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
            let cx = e1[1] * e2[2] - e1[2] * e2[1];
            let cy = e1[2] * e2[0] - e1[0] * e2[2];
            let cz = e1[0] * e2[1] - e1[1] * e2[0];
            let len = (cx * cx + cy * cy + cz * cz).sqrt();
            if len > 1e-8 {
                face_normals.push([cx / len, cy / len, cz / len]);
                face_areas.push(len);
            } else {
                face_normals.push([0.0, 1.0, 0.0]);
                face_areas.push(0.0);
            }
        }

        if self.smooth_angle_deg <= 0.5 {
            let mut out = Vec::with_capacity(n_tris * 3);
            for fnrm in &face_normals {
                out.push(*fnrm);
                out.push(*fnrm);
                out.push(*fnrm);
            }
            return out;
        }

        let cos_thresh = self.smooth_angle_deg.clamp(0.0, 180.0).to_radians().cos();
        let mut vert_faces: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
        for (ti, &[i0, i1, i2]) in self.triangles.iter().enumerate() {
            for idx in [i0, i1, i2] {
                let p = self.positions[idx as usize];
                let key = (
                    (p[0] * 1000.0).round() as i64,
                    (p[1] * 1000.0).round() as i64,
                    (p[2] * 1000.0).round() as i64,
                );
                vert_faces.entry(key).or_default().push(ti);
            }
        }

        let mut out = Vec::with_capacity(n_tris * 3);
        for (ti, &[i0, i1, i2]) in self.triangles.iter().enumerate() {
            let fn_i = face_normals[ti];
            for idx in [i0, i1, i2] {
                let p = self.positions[idx as usize];
                let key = (
                    (p[0] * 1000.0).round() as i64,
                    (p[1] * 1000.0).round() as i64,
                    (p[2] * 1000.0).round() as i64,
                );
                let mut acc = [0.0f32; 3];
                if let Some(adj) = vert_faces.get(&key) {
                    for &tj in adj {
                        let fn_j = face_normals[tj];
                        let dot = fn_i[0] * fn_j[0] + fn_i[1] * fn_j[1] + fn_i[2] * fn_j[2];
                        if dot >= cos_thresh {
                            let w = face_areas[tj].max(1e-5);
                            acc[0] += fn_j[0] * w;
                            acc[1] += fn_j[1] * w;
                            acc[2] += fn_j[2] * w;
                        }
                    }
                }
                let len = (acc[0] * acc[0] + acc[1] * acc[1] + acc[2] * acc[2]).sqrt();
                if len > 1e-8 {
                    out.push([acc[0] / len, acc[1] / len, acc[2] / len]);
                } else {
                    out.push(fn_i);
                }
            }
        }
        out
    }

    pub fn new_empty() -> Self {
        Self::from_raw(Vec::new(), Vec::new())
    }

    /// Return the material palette (guaranteeing at least 1 entry).
    pub fn material_palette(&self) -> &[Material] {
        if self.materials.is_empty() {
            std::slice::from_ref(&self.material)
        } else {
            &self.materials
        }
    }

    /// Return the material assigned to triangle `tri_idx`.
    #[inline]
    pub fn tri_material(&self, tri_idx: usize) -> &Material {
        let m_idx = self.tri_materials.get(tri_idx).copied().unwrap_or(0) as usize;
        self.materials.get(m_idx).unwrap_or(&self.material)
    }

    /// Apply `mat(...)` to this mesh:
    /// - If the mesh has only 1 material (or default), sets it cleanly.
    /// - If sub-parts already carried explicit materials AND some triangles still use the
    ///   default unpainted slot 0 (e.g. `base | add(accent | mat(...)) | mat(base_mat)`),
    ///   paints only the unpainted slot 0 while preserving sub-part accent materials!
    /// - If all sub-parts already had explicit materials, overrides the entire mesh.
    pub fn apply_material(&mut self, mat: Material) {
        if !self.has_explicit_mat && self.materials.len() > 1 {
            // Slot 0 was unpainted default, slots 1.. were explicit sub-part materials: paint slot 0!
            self.materials[0] = mat.clone();
            self.material = mat;
            self.has_explicit_mat = true;
        } else {
            self.material = mat.clone();
            self.materials = vec![mat];
            self.tri_materials = vec![0u16; self.triangles.len()];
            self.has_explicit_mat = true;
        }
    }

    /// Centered axis-aligned box `(w, h, d)`.
    pub fn make_box(w: f32, h: f32, d: f32) -> Self {
        let hx = w * 0.5;
        let hy = h * 0.5;
        let hz = d * 0.5;
        let positions = vec![
            [-hx, -hy, -hz], // 0
            [hx, -hy, -hz],  // 1
            [hx, hy, -hz],   // 2
            [-hx, hy, -hz],  // 3
            [-hx, -hy, hz],  // 4
            [hx, -hy, hz],   // 5
            [hx, hy, hz],    // 6
            [-hx, hy, hz],   // 7
        ];
        // Outward CCW winding
        let triangles = vec![
            // -Z back
            [0, 2, 1],
            [0, 3, 2],
            // +Z front
            [4, 5, 6],
            [4, 6, 7],
            // -X left
            [0, 4, 7],
            [0, 7, 3],
            // +X right
            [1, 2, 6],
            [1, 6, 5],
            // -Y bottom
            [0, 1, 5],
            [0, 5, 4],
            // +Y top
            [3, 7, 6],
            [3, 6, 2],
        ];
        Self::from_raw(positions, triangles)
    }

    /// Closed cylinder along Y axis, centered at origin.
    pub fn make_cylinder(r: f32, h: f32, segs: u32) -> Self {
        let segs = segs.max(3);
        let hy = h * 0.5;
        let mut positions = Vec::with_capacity((segs as usize) * 2 + 2);
        let mut triangles = Vec::with_capacity((segs as usize) * 4);

        let bottom_center = 0u32;
        positions.push([0.0, -hy, 0.0]);
        let top_center = 1u32;
        positions.push([0.0, hy, 0.0]);

        for i in 0..segs {
            let theta = 2.0 * PI * (i as f32) / (segs as f32);
            let x = r * theta.cos();
            let z = r * theta.sin();
            positions.push([x, -hy, z]); // 2 + 2*i
            positions.push([x, hy, z]);  // 2 + 2*i + 1
        }

        for i in 0..segs {
            let next = (i + 1) % segs;
            let b0 = 2 + 2 * i;
            let t0 = b0 + 1;
            let b1 = 2 + 2 * next;
            let t1 = b1 + 1;

            triangles.push([b0, t0, t1]);
            triangles.push([b0, t1, b1]);
            triangles.push([bottom_center, b0, b1]);
            triangles.push([top_center, t1, t0]);
        }

        Self::from_raw(positions, triangles)
    }

    /// UV sphere centered at origin, watertight with shared poles.
    pub fn make_sphere(r: f32, segs: u32) -> Self {
        let segs = segs.max(6);
        let rings = (segs / 2).max(4);
        let mut positions = Vec::new();
        let mut triangles = Vec::new();

        let top_pole = 0u32;
        positions.push([0.0, r, 0.0]);

        for ring in 1..rings {
            let phi = PI * (ring as f32) / (rings as f32);
            let y = r * phi.cos();
            let ring_r = r * phi.sin();
            for s in 0..segs {
                let theta = 2.0 * PI * (s as f32) / (segs as f32);
                positions.push([ring_r * theta.cos(), y, ring_r * theta.sin()]);
            }
        }

        let bottom_pole = positions.len() as u32;
        positions.push([0.0, -r, 0.0]);

        for s in 0..segs {
            let next = (s + 1) % segs;
            triangles.push([top_pole, 1 + next, 1 + s]);
        }

        for ring in 0..(rings - 2) {
            let row0 = 1 + ring * segs;
            let row1 = 1 + (ring + 1) * segs;
            for s in 0..segs {
                let next = (s + 1) % segs;
                let a = row0 + s;
                let b = row0 + next;
                let c = row1 + next;
                let d = row1 + s;
                triangles.push([a, b, c]);
                triangles.push([a, c, d]);
            }
        }

        let last_row = 1 + (rings - 2) * segs;
        for s in 0..segs {
            let next = (s + 1) % segs;
            triangles.push([bottom_pole, last_row + s, last_row + next]);
        }

        Self::from_raw(positions, triangles)
    }

    /// Watertight 3D capsule along Y axis with radius `r` and total height `total_h` (`>= 2*r`).
    pub fn make_capsule(r: f32, total_h: f32, segs: u32) -> Self {
        let r = r.max(1e-3);
        let half_cyl = ((total_h - 2.0 * r) * 0.5).max(0.0);
        if half_cyl < 1e-4 {
            return Self::make_sphere(r, segs);
        }
        let segs = segs.max(6);
        let hemi_rings = (segs / 4).max(3);
        let mut positions = Vec::new();
        let mut triangles = Vec::new();

        let top_pole = 0u32;
        positions.push([0.0, half_cyl + r, 0.0]);

        // Top hemisphere rings (excluding north pole, including upper equator)
        let mut ring_count = 0u32;
        for i in 1..=hemi_rings {
            let phi = (PI * 0.5) * (i as f32) / (hemi_rings as f32);
            let y = half_cyl + r * phi.cos();
            let ring_r = r * phi.sin();
            for s in 0..segs {
                let theta = 2.0 * PI * (s as f32) / (segs as f32);
                positions.push([ring_r * theta.cos(), y, ring_r * theta.sin()]);
            }
            ring_count += 1;
        }
        // Bottom hemisphere rings (including lower equator, excluding south pole)
        for i in 0..hemi_rings {
            let phi = (PI * 0.5) + (PI * 0.5) * (i as f32) / (hemi_rings as f32);
            let y = -half_cyl + r * phi.cos();
            let ring_r = r * phi.sin();
            for s in 0..segs {
                let theta = 2.0 * PI * (s as f32) / (segs as f32);
                positions.push([ring_r * theta.cos(), y, ring_r * theta.sin()]);
            }
            ring_count += 1;
        }

        let bottom_pole = positions.len() as u32;
        positions.push([0.0, -half_cyl - r, 0.0]);

        for s in 0..segs {
            let next = (s + 1) % segs;
            triangles.push([top_pole, 1 + next, 1 + s]);
        }
        for ring in 0..(ring_count - 1) {
            let row0 = 1 + ring * segs;
            let row1 = 1 + (ring + 1) * segs;
            for s in 0..segs {
                let next = (s + 1) % segs;
                let a = row0 + s;
                let b = row0 + next;
                let c = row1 + next;
                let d = row1 + s;
                triangles.push([a, b, c]);
                triangles.push([a, c, d]);
            }
        }
        let last_row = 1 + (ring_count - 1) * segs;
        for s in 0..segs {
            let next = (s + 1) % segs;
            triangles.push([bottom_pole, last_row + s, last_row + next]);
        }

        let mut m = Self::from_raw(positions, triangles);
        m.smooth_angle_deg = 65.0;
        m
    }

    /// Watertight smooth rounded box centered at origin via a welded subdivided cube mapped onto
    /// an exact Minkowski rounded-cuboid surface (`radius` clamped to half of smallest dimension).
    pub fn make_rounded_box(w: f32, h: f32, d: f32, radius: f32, segs: u32) -> Self {
        let hx = (w * 0.5).max(1e-3);
        let hy = (h * 0.5).max(1e-3);
        let hz = (d * 0.5).max(1e-3);
        let rad = radius.clamp(0.0, hx.min(hy).min(hz) * 0.92);
        if rad < 1e-4 {
            return Self::make_box(w, h, d);
        }

        let ihx = (hx - rad).max(0.0);
        let ihy = (hy - rad).max(0.0);
        let ihz = (hz - rad).max(0.0);
        // Grid divisions per face: even number >= 4 gives crisp flat face centers + smooth rounded bevels
        let n = (segs.clamp(1, 5) * 2 + 2) as i32;
        let half_n = n / 2;

        // Concentrate grid samples slightly near the edges/corners so bevels are super smooth!
        let sample_axis = |idx: i32, half_extent: f32, inner: f32| -> f32 {
            let t = idx as f32 / half_n as f32; // -1..1
            let sign = t.signum();
            let a = t.abs();
            // Place first subdivision right at the inner flat boundary, rest spaced across the bevel
            let inner_frac = if half_extent > 1e-5 {
                (inner / half_extent).clamp(0.0, 0.95)
            } else {
                0.0
            };
            let mapped = if a <= 0.5 {
                (a / 0.5) * inner_frac
            } else {
                inner_frac + ((a - 0.5) / 0.5) * (1.0 - inner_frac)
            };
            sign * mapped * half_extent
        };

        let mut positions: Vec<[f32; 3]> = Vec::new();
        let mut vert_map: HashMap<(i32, i32, i32), u32> = HashMap::new();
        let mut get_vert = |ix: i32, iy: i32, iz: i32| -> u32 {
            if let Some(&id) = vert_map.get(&(ix, iy, iz)) {
                return id;
            }
            let px = sample_axis(ix, hx, ihx);
            let py = sample_axis(iy, hy, ihy);
            let pz = sample_axis(iz, hz, ihz);
            let cx = px.clamp(-ihx, ihx);
            let cy = py.clamp(-ihy, ihy);
            let cz = pz.clamp(-ihz, ihz);
            let dx = px - cx;
            let dy = py - cy;
            let dz = pz - cz;
            let len = (dx * dx + dy * dy + dz * dz).sqrt();
            let pos = if len > 1e-6 {
                [
                    cx + (dx / len) * rad,
                    cy + (dy / len) * rad,
                    cz + (dz / len) * rad,
                ]
            } else {
                [px, py, pz]
            };
            let id = positions.len() as u32;
            positions.push(pos);
            vert_map.insert((ix, iy, iz), id);
            id
        };

        let mut triangles: Vec<[u32; 3]> = Vec::with_capacity((6 * n * n * 2) as usize);
        // 6 faces with outward CCW winding
        let faces: [([i32; 3], [i32; 3], [i32; 3]); 6] = [
            ([half_n, 0, 0], [0, 0, -1], [0, 1, 0]),  // +X
            ([-half_n, 0, 0], [0, 0, 1], [0, 1, 0]),  // -X
            ([0, half_n, 0], [1, 0, 0], [0, 0, -1]),  // +Y
            ([0, -half_n, 0], [1, 0, 0], [0, 0, 1]),  // -Y
            ([0, 0, half_n], [1, 0, 0], [0, 1, 0]),   // +Z
            ([0, 0, -half_n], [-1, 0, 0], [0, 1, 0]), // -Z
        ];
        for (base, u_axis, v_axis) in faces {
            for iv in -half_n..half_n {
                for iu in -half_n..half_n {
                    let pt = |u: i32, v: i32| {
                        (
                            base[0] + u_axis[0] * u + v_axis[0] * v,
                            base[1] + u_axis[1] * u + v_axis[1] * v,
                            base[2] + u_axis[2] * u + v_axis[2] * v,
                        )
                    };
                    let p00 = pt(iu, iv);
                    let p10 = pt(iu + 1, iv);
                    let p11 = pt(iu + 1, iv + 1);
                    let p01 = pt(iu, iv + 1);
                    let a = get_vert(p00.0, p00.1, p00.2);
                    let b = get_vert(p10.0, p10.1, p10.2);
                    let c = get_vert(p11.0, p11.1, p11.2);
                    let d = get_vert(p01.0, p01.1, p01.2);
                    triangles.push([a, b, c]);
                    triangles.push([a, c, d]);
                }
            }
        }

        let mut m = Self::from_raw(positions, triangles);
        m.smooth_angle_deg = 65.0;
        m
    }

    /// Closed cone along Y axis, base at `-h/2`, apex at `+h/2`.
    pub fn make_cone(r: f32, h: f32, segs: u32) -> Self {
        let segs = segs.max(3);
        let hy = h * 0.5;
        let mut positions = Vec::with_capacity(segs as usize + 2);
        let mut triangles = Vec::with_capacity(segs as usize * 2);

        let base_center = 0u32;
        positions.push([0.0, -hy, 0.0]);
        let apex = 1u32;
        positions.push([0.0, hy, 0.0]);

        for i in 0..segs {
            let theta = 2.0 * PI * (i as f32) / (segs as f32);
            positions.push([r * theta.cos(), -hy, r * theta.sin()]);
        }

        for i in 0..segs {
            let next = (i + 1) % segs;
            let b0 = 2 + i;
            let b1 = 2 + next;
            triangles.push([b0, apex, b1]);
            triangles.push([base_center, b0, b1]);
        }

        Self::from_raw(positions, triangles)
    }

    /// Watertight torus in the XZ plane (around Y axis).
    pub fn make_torus(major_r: f32, minor_r: f32, major_segs: u32, minor_segs: u32) -> Self {
        let major_segs = major_segs.max(6);
        let minor_segs = minor_segs.max(4);
        let major_r = major_r.max(0.01);
        let minor_r = minor_r.clamp(0.005, major_r * 0.98);

        let mut positions = Vec::with_capacity((major_segs * minor_segs) as usize);
        let mut triangles = Vec::with_capacity((major_segs * minor_segs * 2) as usize);

        for i in 0..major_segs {
            let u = 2.0 * PI * (i as f32) / (major_segs as f32);
            let (su, cu) = u.sin_cos();
            for j in 0..minor_segs {
                let v = 2.0 * PI * (j as f32) / (minor_segs as f32);
                let (sv, cv) = v.sin_cos();
                let ring = major_r + minor_r * cv;
                positions.push([ring * cu, minor_r * sv, ring * su]);
            }
        }

        for i in 0..major_segs {
            let next_i = (i + 1) % major_segs;
            for j in 0..minor_segs {
                let next_j = (j + 1) % minor_segs;
                let a = i * minor_segs + j;
                let b = next_i * minor_segs + j;
                let c = next_i * minor_segs + next_j;
                let d = i * minor_segs + next_j;
                // Outward CCW winding
                triangles.push([a, d, c]);
                triangles.push([a, c, b]);
            }
        }

        Self::from_raw(positions, triangles)
    }

    /// Extrude a 2D closed polygon `[(x, z), ...]` along Y (`[-h/2, +h/2]`) using ear-clipping
    /// for arbitrary simple concave/convex caps. Produces a watertight solid.
    pub fn make_extrude(points_2d: &[[f32; 2]], height: f32) -> Self {
        if points_2d.len() < 3 || height.abs() < 1e-5 {
            return Self::new_empty();
        }
        // Normalize polygon to CCW in XZ plane (positive signed area in (x, -z) / standard (x, y))
        let mut poly: Vec<[f32; 2]> = points_2d.to_vec();
        let signed_area = polygon_area_2d(&poly);
        if signed_area.abs() < 1e-7 {
            return Self::new_empty();
        }
        if signed_area < 0.0 {
            poly.reverse();
        }

        let n = poly.len();
        let hy = height.abs() * 0.5;
        let mut positions = Vec::with_capacity(n * 2);
        // Bottom ring: 0..n at y = -hy; Top ring: n..2n at y = +hy
        for &[x, z] in &poly {
            positions.push([x, -hy, z]);
        }
        for &[x, z] in &poly {
            positions.push([x, hy, z]);
        }

        let mut triangles = Vec::new();
        // Side quads (in XZ where +Y is up, CCW in (x,z) means edge i->next has outward normal on right when viewed from +Y)
        // Verify orientation: e_side = (p_next - p_i) = (dx, 0, dz), e_up = (0, +h, 0).
        // e_side x e_up = (-dz*h, 0, dx*h). For CCW in (x, z), interior is on left = (-dz, dx), so outward is (+dz, -dx) = e_up x e_side!
        // Therefore outward CCW winding is [b0, t0, t1], [b0, t1, b1].
        for i in 0..n {
            let next = (i + 1) % n;
            let b0 = i as u32;
            let b1 = next as u32;
            let t0 = (n + i) as u32;
            let t1 = (n + next) as u32;
            triangles.push([b0, t0, t1]);
            triangles.push([b0, t1, b1]);
        }

        // Ear-clipping triangulation of the 2D polygon
        let cap_tris = ear_clip_2d(&poly);
        for [a, b, c] in cap_tris {
            // In XZ with CCW (x,z), (p_b - p_a) x (p_c - p_a) has Y = -(dx1*dz2 - dz1*dx2) < 0 (points -Y!).
            // So [a, b, c] points -Y (bottom cap), and [n+a, n+c, n+b] points +Y (top cap)!
            triangles.push([a as u32, b as u32, c as u32]);
            triangles.push([(n + a) as u32, (n + c) as u32, (n + b) as u32]);
        }

        Self::from_raw(positions, triangles)
    }

    /// 2D rectangle in the XY plane extruded symmetrically along Z (`[-depth/2, +depth/2]`).
    pub fn make_rect(w: f32, h: f32, depth: f32) -> Self {
        Self::make_box(w.max(0.01), h.max(0.01), depth.max(0.02))
    }

    /// 2D circle/disc in the XY plane extruded symmetrically along Z (`[-depth/2, +depth/2]`).
    pub fn make_circle(r: f32, segs: u32, depth: f32) -> Self {
        let mut m = Self::make_cylinder(r.max(0.01), depth.max(0.02), segs.max(6));
        m.rotate_deg(90.0, 0.0, 0.0);
        m
    }

    /// 2D stadium/capsule in the XY plane (width `2*r`, total height `h`) extruded along Z.
    pub fn make_capsule2d(r: f32, h: f32, segs: u32, depth: f32) -> Self {
        let r = r.max(0.01);
        let half_seg = (segs.max(8) / 2).max(4);
        let half_cyl = ((h - 2.0 * r) * 0.5).max(0.0);
        if half_cyl <= 1e-4 {
            return Self::make_circle(r, segs.max(8), depth);
        }
        let mut pts = Vec::with_capacity((half_seg as usize + 1) * 2);
        // Top semicircle from 0..=PI (CCW)
        for i in 0..=half_seg {
            let a = PI * (i as f32) / (half_seg as f32);
            pts.push([r * a.cos(), half_cyl + r * a.sin()]);
        }
        // Bottom semicircle from PI..=2*PI (CCW)
        for i in 0..=half_seg {
            let a = PI + PI * (i as f32) / (half_seg as f32);
            pts.push([r * a.cos(), -half_cyl + r * a.sin()]);
        }
        Self::make_poly_xy(&pts, depth)
    }

    /// Extrude a 2D closed polygon `[(x, y), ...]` in the XY plane along Z (`[-depth/2, +depth/2]`).
    /// Produces a watertight solid with outward CCW winding facing +Z/-Z.
    pub fn make_poly_xy(points_xy: &[[f32; 2]], depth: f32) -> Self {
        if points_xy.len() < 3 || depth.abs() < 1e-5 {
            return Self::new_empty();
        }
        let mut poly: Vec<[f32; 2]> = points_xy.to_vec();
        let signed_area = polygon_area_2d(&poly);
        if signed_area.abs() < 1e-7 {
            return Self::new_empty();
        }
        if signed_area < 0.0 {
            poly.reverse();
        }

        let n = poly.len();
        let hz = depth.abs().max(0.02) * 0.5;
        let mut positions = Vec::with_capacity(n * 2);
        // Back ring: 0..n at z = -hz; Front ring: n..2n at z = +hz
        for &[x, y] in &poly {
            positions.push([x, y, -hz]);
        }
        for &[x, y] in &poly {
            positions.push([x, y, hz]);
        }

        let mut triangles = Vec::new();
        for i in 0..n {
            let next = (i + 1) % n;
            let b0 = i as u32;
            let b1 = next as u32;
            let f0 = (n + i) as u32;
            let f1 = (n + next) as u32;
            triangles.push([b0, b1, f1]);
            triangles.push([b0, f1, f0]);
        }

        let cap_tris = ear_clip_2d(&poly);
        for [a, b, c] in cap_tris {
            // Back cap (-Z outward) and Front cap (+Z outward)
            triangles.push([a as u32, c as u32, b as u32]);
            triangles.push([(n + a) as u32, (n + b) as u32, (n + c) as u32]);
        }

        Self::from_raw(positions, triangles)
    }

    /// Watertight procedural fBm heightfield terrain slab (`w` x `d` in XZ, `segs x segs` grid).
    /// Includes closed side skirts down to a flat base slab so `is_watertight()` is strictly true.
    pub fn make_terrain(w: f32, d: f32, seed: u32, amp: f32, freq: f32, segs: u32) -> Self {
        let w = w.max(0.5);
        let d = d.max(0.5);
        let n = segs.clamp(4, 64) as usize;
        let stride = n + 1;
        let base_y = -(amp.abs().max(0.4) + 1.0);
        let freq = freq.max(0.005);

        let fbm_height = |x: f32, z: f32| -> f32 {
            let mut sum = 0.0f32;
            let mut a = 1.0f32;
            let mut f = freq;
            let mut norm = 0.0f32;
            for oct in 0..4u32 {
                let nval = terrain_noise_2d(x * f + (seed as f32) * 13.7 + oct as f32 * 31.3, z * f + (seed as f32) * 7.3);
                sum += (nval * 2.0 - 1.0) * a;
                norm += a;
                a *= 0.5;
                f *= 2.05;
            }
            if norm > 0.0 {
                (sum / norm) * amp
            } else {
                0.0
            }
        };

        // Top grid: 0 .. stride*stride
        // Bottom grid: stride*stride .. 2*stride*stride (exact matching vertex grid for guaranteed watertight manifold!)
        let grid_verts = stride * stride;
        let mut positions = Vec::with_capacity(grid_verts * 2);
        for iz in 0..=n {
            let tz = (iz as f32) / (n as f32) - 0.5;
            let z = tz * d;
            for ix in 0..=n {
                let tx = (ix as f32) / (n as f32) - 0.5;
                let x = tx * w;
                positions.push([x, fbm_height(x, z), z]);
            }
        }
        for iz in 0..=n {
            let tz = (iz as f32) / (n as f32) - 0.5;
            let z = tz * d;
            for ix in 0..=n {
                let tx = (ix as f32) / (n as f32) - 0.5;
                let x = tx * w;
                positions.push([x, base_y, z]);
            }
        }

        let top = |ix: usize, iz: usize| -> u32 { (iz * stride + ix) as u32 };
        let bot = |ix: usize, iz: usize| -> u32 { (grid_verts + iz * stride + ix) as u32 };

        let mut triangles = Vec::with_capacity(n * n * 4 + n * 8);

        // Top surface (+Y outward) and bottom surface (-Y outward)
        for iz in 0..n {
            for ix in 0..n {
                let t00 = top(ix, iz);
                let t10 = top(ix + 1, iz);
                let t01 = top(ix, iz + 1);
                let t11 = top(ix + 1, iz + 1);
                // Top: (t01 - t00) x (t10 - t00) = (0,0,+dz) x (+dx,0,0) = (0, +dx*dz, 0) -> +Y!
                triangles.push([t00, t01, t11]);
                triangles.push([t00, t11, t10]);

                let b00 = bot(ix, iz);
                let b10 = bot(ix + 1, iz);
                let b01 = bot(ix, iz + 1);
                let b11 = bot(ix + 1, iz + 1);
                // Bottom (-Y outward)
                triangles.push([b00, b11, b01]);
                triangles.push([b00, b10, b11]);
            }
        }

        // Four perimeter skirts (strictly sharing edges with top and bottom grids -> 100% watertight!)
        // Back edge (iz = 0, outward -Z)
        for ix in 0..n {
            let t0 = top(ix, 0);
            let t1 = top(ix + 1, 0);
            let b0 = bot(ix, 0);
            let b1 = bot(ix + 1, 0);
            triangles.push([t0, t1, b1]);
            triangles.push([t0, b1, b0]);
        }
        // Front edge (iz = n, outward +Z)
        for ix in 0..n {
            let t0 = top(ix, n);
            let t1 = top(ix + 1, n);
            let b0 = bot(ix, n);
            let b1 = bot(ix + 1, n);
            triangles.push([t0, b1, t1]);
            triangles.push([t0, b0, b1]);
        }
        // Left edge (ix = 0, outward -X)
        for iz in 0..n {
            let t0 = top(0, iz);
            let t1 = top(0, iz + 1);
            let b0 = bot(0, iz);
            let b1 = bot(0, iz + 1);
            triangles.push([t0, b1, t1]);
            triangles.push([t0, b0, b1]);
        }
        // Right edge (ix = n, outward +X)
        for iz in 0..n {
            let t0 = top(n, iz);
            let t1 = top(n, iz + 1);
            let b0 = bot(n, iz);
            let b1 = bot(n, iz + 1);
            triangles.push([t0, t1, b1]);
            triangles.push([t0, b1, b0]);
        }

        let mut m = Self::from_raw(positions, triangles);
        m.smooth_angle_deg = 60.0;
        m
    }

    /// Lathe / revolve a 2D profile `[(radius, y), ...]` around the Y axis.
    /// Automatically caps open top/bottom ends so the result is always watertight.
    pub fn make_revolve(profile: &[[f32; 2]], segs: u32) -> Self {
        let segs = segs.max(6);
        if profile.len() < 2 {
            return Self::new_empty();
        }
        // Ensure profile runs bottom-to-top (increasing Y) for consistent outward winding
        let mut prof: Vec<[f32; 2]> = profile
            .iter()
            .map(|&[r, y]| [r.max(0.0), y])
            .collect();
        if prof.last().unwrap()[1] < prof.first().unwrap()[1] {
            prof.reverse();
        }

        let mut positions: Vec<[f32; 3]> = Vec::new();
        let mut triangles: Vec<[u32; 3]> = Vec::new();

        // Build ring index for each profile vertex (pole single vertex if r <= 1e-4)
        enum Ring {
            Pole(u32),
            Circle(u32), // starting index of `segs` vertices
        }
        let mut rings = Vec::with_capacity(prof.len());
        for &[r, y] in &prof {
            if r <= 1e-4 {
                let idx = positions.len() as u32;
                positions.push([0.0, y, 0.0]);
                rings.push(Ring::Pole(idx));
            } else {
                let start = positions.len() as u32;
                for s in 0..segs {
                    let theta = 2.0 * PI * (s as f32) / (segs as f32);
                    positions.push([r * theta.cos(), y, r * theta.sin()]);
                }
                rings.push(Ring::Circle(start));
            }
        }

        // Bottom cap if first ring is a circle
        if let Ring::Circle(start) = rings[0] {
            let center = positions.len() as u32;
            positions.push([0.0, prof[0][1], 0.0]);
            for s in 0..segs {
                let next = (s + 1) % segs;
                triangles.push([center, start + s, start + next]);
            }
        }

        // Connect adjacent rings
        for k in 0..(rings.len() - 1) {
            match (&rings[k], &rings[k + 1]) {
                (Ring::Circle(r0), Ring::Circle(r1)) => {
                    for s in 0..segs {
                        let next = (s + 1) % segs;
                        let a = r0 + s;
                        let b = r0 + next;
                        let c = r1 + next;
                        let d = r1 + s;
                        triangles.push([a, d, c]);
                        triangles.push([a, c, b]);
                    }
                }
                (Ring::Pole(p), Ring::Circle(r1)) => {
                    for s in 0..segs {
                        let next = (s + 1) % segs;
                        triangles.push([*p, r1 + s, r1 + next]);
                    }
                }
                (Ring::Circle(r0), Ring::Pole(p)) => {
                    for s in 0..segs {
                        let next = (s + 1) % segs;
                        triangles.push([r0 + s, *p, r0 + next]);
                    }
                }
                (Ring::Pole(_), Ring::Pole(_)) => {}
            }
        }

        // Top cap if last ring is a circle
        if let Ring::Circle(start) = rings[rings.len() - 1] {
            let center = positions.len() as u32;
            positions.push([0.0, prof[prof.len() - 1][1], 0.0]);
            for s in 0..segs {
                let next = (s + 1) % segs;
                triangles.push([center, start + next, start + s]);
            }
        }

        Self::from_raw(positions, triangles)
    }

    /// Sweep a circular tube of `radius` along a 3D polyline using parallel-transport (Bishop) frames,
    /// with closed end caps so the mesh is watertight.
    pub fn make_tube(points: &[[f32; 3]], radius: f32, segs: u32) -> Self {
        let segs = segs.max(5);
        let radius = radius.max(0.005);
        if points.len() < 2 {
            return Self::new_empty();
        }

        // Filter duplicate consecutive points
        let mut pts: Vec<[f32; 3]> = Vec::with_capacity(points.len());
        for &p in points {
            if let Some(&prev) = pts.last() {
                if v3_len(v3_sub(p, prev)) < 1e-5 {
                    continue;
                }
            }
            pts.push(p);
        }
        if pts.len() < 2 {
            return Self::new_empty();
        }

        let n = pts.len();
        let mut tangents = Vec::with_capacity(n);
        for i in 0..n {
            let t = if i == 0 {
                v3_norm(v3_sub(pts[1], pts[0]))
            } else if i == n - 1 {
                v3_norm(v3_sub(pts[n - 1], pts[n - 2]))
            } else {
                let t0 = v3_norm(v3_sub(pts[i], pts[i - 1]));
                let t1 = v3_norm(v3_sub(pts[i + 1], pts[i]));
                let avg = v3_add(t0, t1);
                if v3_len(avg) > 1e-4 {
                    v3_norm(avg)
                } else {
                    t0
                }
            };
            tangents.push(t);
        }

        // Initial perpendicular frame
        let t0 = tangents[0];
        let ref_up = if t0[1].abs() < 0.9 {
            [0.0, 1.0, 0.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let mut normal = v3_norm(v3_cross(t0, ref_up));
        let mut binormal = v3_norm(v3_cross(t0, normal));

        let mut positions = Vec::with_capacity(n * segs as usize + 2);
        let mut triangles = Vec::with_capacity(((n - 1) * 2 + 2) * segs as usize);

        for i in 0..n {
            if i > 0 {
                let prev_t = tangents[i - 1];
                let cur_t = tangents[i];
                let axis = v3_cross(prev_t, cur_t);
                let sin_a = v3_len(axis);
                if sin_a > 1e-5 {
                    let cos_a = v3_dot(prev_t, cur_t).clamp(-1.0, 1.0);
                    let ang = sin_a.atan2(cos_a);
                    let u = v3_mul(axis, 1.0 / sin_a);
                    normal = v3_norm(rotate_around_axis(normal, u, ang));
                }
                // Re-orthogonalize
                normal = v3_norm(v3_sub(normal, v3_mul(cur_t, v3_dot(normal, cur_t))));
                binormal = v3_norm(v3_cross(cur_t, normal));
            }
            for s in 0..segs {
                let theta = 2.0 * PI * (s as f32) / (segs as f32);
                let (st, ct) = theta.sin_cos();
                let off = v3_add(v3_mul(normal, radius * ct), v3_mul(binormal, radius * st));
                positions.push(v3_add(pts[i], off));
            }
        }

        // Tube surface quads (tangent x normal = binormal -> angle increases normal->binormal -> outward is radial)
        for i in 0..(n - 1) {
            let r0 = (i as u32) * segs;
            let r1 = ((i + 1) as u32) * segs;
            for s in 0..segs {
                let next = (s + 1) % segs;
                let a = r0 + s;
                let b = r0 + next;
                let c = r1 + next;
                let d = r1 + s;
                triangles.push([a, c, d]);
                triangles.push([a, b, c]);
            }
        }

        // Start cap (normal = -tangents[0])
        let start_center = positions.len() as u32;
        positions.push(pts[0]);
        for s in 0..segs {
            let next = (s + 1) % segs;
            triangles.push([start_center, next, s]);
        }

        // End cap (normal = +tangents[n-1])
        let end_center = positions.len() as u32;
        positions.push(pts[n - 1]);
        let last_ring = ((n - 1) as u32) * segs;
        for s in 0..segs {
            let next = (s + 1) % segs;
            triangles.push([end_center, last_ring + s, last_ring + next]);
        }

        Self::from_raw(positions, triangles)
    }

    /// Static ground plane (thin slab marked `is_plane = true`).
    pub fn make_plane(w: f32, d: f32) -> Self {
        let mut m = Self::make_box(w, 0.05, d);
        m.is_plane = true;
        m
    }

    pub fn translate(&mut self, dx: f32, dy: f32, dz: f32) {
        for p in &mut self.positions {
            p[0] += dx;
            p[1] += dy;
            p[2] += dz;
        }
        if let Some(skin) = self.skin.as_mut() {
            skin.apply_affine(|p| [p[0] + dx, p[1] + dy, p[2] + dz]);
        }
    }

    /// Euler XYZ rotation in degrees.
    pub fn rotate_deg(&mut self, rx_deg: f32, ry_deg: f32, rz_deg: f32) {
        let (sx, cx) = rx_deg.to_radians().sin_cos();
        let (sy, cy) = ry_deg.to_radians().sin_cos();
        let (sz, cz) = rz_deg.to_radians().sin_cos();

        let rot_vec = |v: [f32; 3]| -> [f32; 3] {
            let y1 = v[1] * cx - v[2] * sx;
            let z1 = v[1] * sx + v[2] * cx;
            let x1 = v[0];
            let x2 = x1 * cy + z1 * sy;
            let z2 = -x1 * sy + z1 * cy;
            let y2 = y1;
            let x3 = x2 * cz - y2 * sz;
            let y3 = x2 * sz + y2 * cz;
            let z3 = z2;
            [x3, y3, z3]
        };

        for p in &mut self.positions {
            *p = rot_vec(*p);
        }
        for n in &mut self.normals {
            *n = rot_vec(*n);
        }
        if let Some(skin) = self.skin.as_mut() {
            skin.apply_affine(rot_vec);
        }
    }

    pub fn scale(&mut self, sx: f32, sy: f32, sz: f32) {
        let flip = (sx * sy * sz) < 0.0;
        if let Some(skin) = self.skin.as_mut() {
            skin.apply_affine(|p| [p[0] * sx, p[1] * sy, p[2] * sz]);
        }
        for p in &mut self.positions {
            p[0] *= sx;
            p[1] *= sy;
            p[2] *= sz;
        }
        if !self.normals.is_empty() {
            let isx = if sx.abs() > 1e-6 { 1.0 / sx } else { 0.0 };
            let isy = if sy.abs() > 1e-6 { 1.0 / sy } else { 0.0 };
            let isz = if sz.abs() > 1e-6 { 1.0 / sz } else { 0.0 };
            for n in &mut self.normals {
                let nx = n[0] * isx;
                let ny = n[1] * isy;
                let nz = n[2] * isz;
                let len = (nx * nx + ny * ny + nz * nz).sqrt();
                if len > 1e-8 {
                    *n = [nx / len, ny / len, nz / len];
                }
            }
        }
        if flip {
            for t in &mut self.triangles {
                t.swap(1, 2);
            }
        }
    }

    /// Smoothly chamfer/bevel corners towards the mesh centroid by `r` (preserves manifold topology).
    pub fn bevel(&mut self, mode: &str, r: f32, _segs: u32) {
        if r <= 0.0 || self.positions.is_empty() {
            return;
        }
        let bb = self.aabb();
        let c = bb.center();
        let he = bb.half_extents();
        let clamped_r = r.min(he[0].min(he[1]).min(he[2]) * 0.45);
        self.drop_skin("bevel");
        for p in &mut self.positions {
            match mode {
                "vertical" => {
                    let dx = p[0] - c[0];
                    let dz = p[2] - c[2];
                    let len = (dx * dx + dz * dz).sqrt();
                    if len > 1e-5 {
                        let factor = ((len - clamped_r * 0.25) / len).max(0.5);
                        p[0] = c[0] + dx * factor;
                        p[2] = c[2] + dz * factor;
                    }
                }
                "top" => {
                    if p[1] > c[1] {
                        p[0] = c[0] + (p[0] - c[0]) * 0.96;
                        p[2] = c[2] + (p[2] - c[2]) * 0.96;
                    }
                }
                "bottom" => {
                    if p[1] < c[1] {
                        p[0] = c[0] + (p[0] - c[0]) * 0.96;
                        p[2] = c[2] + (p[2] - c[2]) * 0.96;
                    }
                }
                _ => {
                    let dx = p[0] - c[0];
                    let dy = p[1] - c[1];
                    let dz = p[2] - c[2];
                    let len = (dx * dx + dy * dy + dz * dz).sqrt();
                    if len > 1e-5 {
                        let factor = ((len - clamped_r * 0.2) / len).max(0.5);
                        p[0] = c[0] + dx * factor;
                        p[1] = c[1] + dy * factor;
                        p[2] = c[2] + dz * factor;
                    }
                }
            }
        }
    }

    /// Append another mesh (`add` / `join`), preserving per-triangle materials and checking gaps.
    fn drop_skin(&mut self, op_name: &str) {
        if self.skin.take().is_some() {
            self.warnings.push(format!("{}() drops the skeletal animation of its operands", op_name));
        }
    }

    pub fn merge_with(&mut self, other: &GeomMesh, op_name: &str) {
        if other.skin.is_some() && self.skin.is_none() {
            self.warnings.push(format!("{}() drops the skeletal animation of its operands", op_name));
        }
        self.drop_skin(op_name);
        let a = self.aabb();
        let b = other.aabb();
        let gap = a.gap_to(&b);
        if gap > 1e-4 && gap < 0.02 {
            self.warnings.push(format!(
                "parts in {}() almost touch (gap {:.4}m); overlap slightly or separate intentionally",
                op_name, gap
            ));
        }

        if self.materials.is_empty() {
            self.materials.push(self.material.clone());
        }
        if self.tri_materials.len() < self.triangles.len() {
            self.tri_materials.resize(self.triangles.len(), 0);
        }

        let other_mats = other.material_palette();
        let mut remap = Vec::with_capacity(other_mats.len());
        for (mi, om) in other_mats.iter().enumerate() {
            // If `other` had no explicit material and we already do, inherit slot 0 cleanly
            if !other.has_explicit_mat && mi == 0 && other_mats.len() == 1 {
                remap.push(0u16);
                continue;
            }
            // If `self` has only the unpainted default slot 0 and `other` has an explicit mat,
            // keep slot 0 as default and append `other`'s mat at slot 1+ so a later `| mat(...)`
            // only paints slot 0 while preserving `other`'s explicit accent material!
            let existing = if !self.has_explicit_mat {
                self.materials
                    .iter()
                    .enumerate()
                    .skip(1)
                    .find(|(_, m)| *m == om)
                    .map(|(idx, _)| idx)
            } else {
                self.materials.iter().position(|m| m == om)
            };
            if let Some(idx) = existing {
                remap.push(idx as u16);
            } else {
                let idx = self.materials.len() as u16;
                self.materials.push(om.clone());
                remap.push(idx);
            }
        }

        let base = self.positions.len() as u32;
        let has_uv_any = (!self.uvs.is_empty() && self.uvs.len() == self.positions.len())
            || (!other.uvs.is_empty() && other.uvs.len() == other.positions.len());
        if has_uv_any {
            if self.uvs.len() != self.positions.len() {
                self.uvs.resize(self.positions.len(), [0.0, 0.0]);
            }
            if other.uvs.len() == other.positions.len() {
                self.uvs.extend_from_slice(&other.uvs);
            } else {
                self.uvs
                    .resize(self.positions.len() + other.positions.len(), [0.0, 0.0]);
            }
        }

        let has_norm_both = !self.normals.is_empty()
            && self.normals.len() == self.positions.len()
            && !other.normals.is_empty()
            && other.normals.len() == other.positions.len();
        if has_norm_both {
            self.normals.extend_from_slice(&other.normals);
        } else {
            self.normals.clear();
        }

        self.positions.extend_from_slice(&other.positions);
        for (ti, t) in other.triangles.iter().enumerate() {
            self.triangles.push([t[0] + base, t[1] + base, t[2] + base]);
            let old_m = other.tri_materials.get(ti).copied().unwrap_or(0) as usize;
            self.tri_materials
                .push(remap.get(old_m).copied().unwrap_or(0));
        }
        self.warnings.extend(other.warnings.iter().cloned());
    }

    /// Exact CSG subtraction (`self - tool`).
    pub fn csg_subtract(&mut self, tool: &GeomMesh) {
        if self.aabb().overlap_depth(&tool.aabb()) <= 0.0 {
            self.warnings
                .push("cut() tool does not intersect target part bounding box".to_string());
            return;
        }
        let mut prev_warnings = std::mem::take(&mut self.warnings);
        prev_warnings.extend(tool.warnings.iter().cloned());
        let mut res = csg::csg_subtract(self, tool);
        res.warnings = prev_warnings;
        *self = res;
    }

    /// Exact CSG intersection (`self ∩ tool`).
    pub fn csg_intersect(&mut self, tool: &GeomMesh) {
        if self.aabb().overlap_depth(&tool.aabb()) <= 0.0 {
            self.warnings
                .push("intersect() tool does not overlap target part bounding box".to_string());
            return;
        }
        let mut prev_warnings = std::mem::take(&mut self.warnings);
        prev_warnings.extend(tool.warnings.iter().cloned());
        let mut res = csg::csg_intersect(self, tool);
        res.warnings = prev_warnings;
        *self = res;
    }

    /// Mirror along `x`, `y`, or `z` and merge with self.
    pub fn mirror(&mut self, axis: &str) {
        let mut copy = self.clone();
        match axis {
            "x" => copy.scale(-1.0, 1.0, 1.0),
            "y" => copy.scale(1.0, -1.0, 1.0),
            "z" => copy.scale(1.0, 1.0, -1.0),
            _ => {}
        }
        self.merge_with(&copy, "mirror");
    }

    /// Linear array of `n` copies offset by `step`.
    pub fn array(&mut self, n: u32, step: [f32; 3]) {
        if n <= 1 {
            return;
        }
        let original = self.clone();
        for i in 1..n {
            let mut copy = original.clone();
            copy.translate(
                step[0] * i as f32,
                step[1] * i as f32,
                step[2] * i as f32,
            );
            self.merge_with(&copy, "array");
        }
    }

    pub fn aabb(&self) -> Aabb {
        let mut bb = Aabb::empty();
        for &p in &self.positions {
            bb.expand_point(p);
        }
        if self.positions.is_empty() {
            bb.min = [0.0; 3];
            bb.max = [0.0; 3];
        }
        bb
    }

    /// Signed mesh volume via divergence theorem (tetrahedron sum).
    pub fn volume(&self) -> f32 {
        let mut vol6 = 0.0f64;
        for &[i0, i1, i2] in &self.triangles {
            let a = self.positions[i0 as usize];
            let b = self.positions[i1 as usize];
            let c = self.positions[i2 as usize];
            let (ax, ay, az) = (a[0] as f64, a[1] as f64, a[2] as f64);
            let (bx, by, bz) = (b[0] as f64, b[1] as f64, b[2] as f64);
            let (cx, cy, cz) = (c[0] as f64, c[1] as f64, c[2] as f64);
            let cross_x = by * cz - bz * cy;
            let cross_y = bz * cx - bx * cz;
            let cross_z = bx * cy - by * cx;
            vol6 += ax * cross_x + ay * cross_y + az * cross_z;
        }
        (vol6.abs() / 6.0) as f32
    }

    /// Checks closed 2-manifold watertightness: every directed edge `(u,v)` has an opposite `(v,u)`.
    pub fn is_watertight(&self) -> bool {
        if self.triangles.is_empty() {
            return false;
        }
        let quant = |p: [f32; 3]| -> (i64, i64, i64) {
            (
                (p[0] * 10_000.0).round() as i64,
                (p[1] * 10_000.0).round() as i64,
                (p[2] * 10_000.0).round() as i64,
            )
        };
        let mut edges: HashMap<((i64, i64, i64), (i64, i64, i64)), i32> = HashMap::new();
        for &[i0, i1, i2] in &self.triangles {
            let v = [
                quant(self.positions[i0 as usize]),
                quant(self.positions[i1 as usize]),
                quant(self.positions[i2 as usize]),
            ];
            for e in 0..3 {
                let a = v[e];
                let b = v[(e + 1) % 3];
                if a == b {
                    continue;
                }
                if a < b {
                    *edges.entry((a, b)).or_insert(0) += 1;
                } else {
                    *edges.entry((b, a)).or_insert(0) -= 1;
                }
            }
        }
        !edges.is_empty() && edges.values().all(|&count| count == 0)
    }

    /// Generate the agent-facing geometric report for this part.
    pub fn report(&self, name: &str) -> GeomPartReport {
        let bb = self.aabb();
        let wt = self.is_watertight();
        let vol = (self.volume() * 1000.0).round() / 1000.0;
        let round3 = |a: [f32; 3]| -> [f32; 3] {
            [
                (a[0] * 1000.0).round() / 1000.0,
                (a[1] * 1000.0).round() / 1000.0,
                (a[2] * 1000.0).round() / 1000.0,
            ]
        };
        GeomPartReport {
            part: name.to_string(),
            wt: if wt { "ok".to_string() } else { "leak".to_string() },
            faces: self.triangles.len(),
            verts: self.positions.len(),
            vol,
            bbox: [round3(bb.min), round3(bb.max)],
            warnings: self.warnings.clone(),
        }
    }
}

// ============================================================================
// 2D Ear-Clipping & 3D Vector Math Helpers
// ============================================================================

fn polygon_area_2d(pts: &[[f32; 2]]) -> f32 {
    let mut sum = 0.0f32;
    let n = pts.len();
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum * 0.5
}

fn cross_2d(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

fn point_in_tri_2d(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    let c1 = cross_2d(a, b, p);
    let c2 = cross_2d(b, c, p);
    let c3 = cross_2d(c, a, p);
    c1 >= -1e-6 && c2 >= -1e-6 && c3 >= -1e-6
}

fn ear_clip_2d(poly: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let mut indices: Vec<usize> = (0..poly.len()).collect();
    let mut tris = Vec::with_capacity(poly.len().saturating_sub(2));
    let mut guard = poly.len() * poly.len() + 8;

    while indices.len() > 3 && guard > 0 {
        guard -= 1;
        let m = indices.len();
        let mut clipped = false;
        for i in 0..m {
            let prev = indices[(i + m - 1) % m];
            let cur = indices[i];
            let next = indices[(i + 1) % m];
            let a = poly[prev];
            let b = poly[cur];
            let c = poly[next];
            if cross_2d(a, b, c) <= 1e-6 {
                continue; // reflex or collinear
            }
            let mut any_inside = false;
            for &other in &indices {
                if other == prev || other == cur || other == next {
                    continue;
                }
                if point_in_tri_2d(poly[other], a, b, c) {
                    any_inside = true;
                    break;
                }
            }
            if !any_inside {
                tris.push([prev, cur, next]);
                indices.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Fallback fan on degenerate polygon
            break;
        }
    }
    if indices.len() == 3 {
        tris.push([indices[0], indices[1], indices[2]]);
    } else if indices.len() > 3 {
        for k in 1..(indices.len() - 1) {
            tris.push([indices[0], indices[k], indices[k + 1]]);
        }
    }
    tris
}

#[inline]
fn v3_add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
fn v3_sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
fn v3_mul(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline]
fn v3_dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
fn v3_cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
#[inline]
fn v3_len(a: [f32; 3]) -> f32 {
    v3_dot(a, a).sqrt()
}
#[inline]
fn v3_norm(a: [f32; 3]) -> [f32; 3] {
    let l = v3_len(a);
    if l > 1e-6 {
        v3_mul(a, 1.0 / l)
    } else {
        [0.0, 1.0, 0.0]
    }
}
fn rotate_around_axis(v: [f32; 3], axis: [f32; 3], angle: f32) -> [f32; 3] {
    let (s, c) = angle.sin_cos();
    let kxv = v3_cross(axis, v);
    let kdv = v3_dot(axis, v);
    v3_add(
        v3_add(v3_mul(v, c), v3_mul(kxv, s)),
        v3_mul(axis, kdv * (1.0 - c)),
    )
}

/// Parse `"#rrggbb"` hex color into sRGB `[f32; 3]`.
pub fn parse_hex_color(s: &str) -> Result<[f32; 3], String> {
    let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if hex.len() != 6 {
        return Err(format!("invalid hex color '{}': expected #rrggbb", s));
    }
    let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| format!("invalid hex color '{}'", s))?;
    let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| format!("invalid hex color '{}'", s))?;
    let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| format!("invalid hex color '{}'", s))?;
    Ok([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0])
}

/// Export a set of named multi-material meshes as a valid binary glTF 2.0 (`.glb`) buffer.
pub fn export_scene_glb(parts: &[(&str, &GeomMesh)]) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let mut buffer_views = Vec::new();
    let mut accessors = Vec::new();
    let mut materials = Vec::new();
    let mut meshes = Vec::new();
    let mut nodes = Vec::new();
    let mut scene_nodes = Vec::new();

    for (idx, (name, mesh)) in parts.iter().enumerate() {
        if mesh.positions.is_empty() || mesh.triangles.is_empty() {
            continue;
        }
        let bb = mesh.aabb();

        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let pos_offset = bin.len();
        for p in &mesh.positions {
            for &coord in p {
                bin.extend_from_slice(&coord.to_le_bytes());
            }
        }
        let pos_len = bin.len() - pos_offset;
        let pos_bv = buffer_views.len();
        buffer_views.push(serde_json::json!({
            "buffer": 0,
            "byteOffset": pos_offset,
            "byteLength": pos_len,
            "target": 34962
        }));
        let pos_acc = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": pos_bv,
            "componentType": 5126,
            "count": mesh.positions.len(),
            "type": "VEC3",
            "min": bb.min,
            "max": bb.max
        }));

        // Group triangles by material slot for true multi-material glTF primitives
        let palette = mesh.material_palette();
        let mut buckets: Vec<Vec<[u32; 3]>> = vec![Vec::new(); palette.len()];
        for (ti, &tri) in mesh.triangles.iter().enumerate() {
            let mi = (mesh.tri_materials.get(ti).copied().unwrap_or(0) as usize)
                .min(palette.len() - 1);
            buckets[mi].push(tri);
        }

        let mut primitives = Vec::new();
        for (mi, tris) in buckets.into_iter().enumerate() {
            if tris.is_empty() {
                continue;
            }
            let idx_offset = bin.len();
            for t in &tris {
                for &v in t {
                    bin.extend_from_slice(&v.to_le_bytes());
                }
            }
            let idx_len = bin.len() - idx_offset;
            let idx_bv = buffer_views.len();
            buffer_views.push(serde_json::json!({
                "buffer": 0,
                "byteOffset": idx_offset,
                "byteLength": idx_len,
                "target": 34963
            }));
            let idx_acc = accessors.len();
            accessors.push(serde_json::json!({
                "bufferView": idx_bv,
                "componentType": 5125,
                "count": tris.len() * 3,
                "type": "SCALAR"
            }));

            let mat_idx = materials.len();
            let m = &palette[mi];
            materials.push(serde_json::json!({
                "name": format!("{}_mat_{}", name, mi),
                "pbrMetallicRoughness": {
                    "baseColorFactor": [m.color[0], m.color[1], m.color[2], m.opacity],
                    "metallicFactor": m.metallic,
                    "roughnessFactor": m.roughness
                },
                "emissiveFactor": [m.color[0] * m.emissive, m.color[1] * m.emissive, m.color[2] * m.emissive]
            }));

            primitives.push(serde_json::json!({
                "attributes": { "POSITION": pos_acc },
                "indices": idx_acc,
                "material": mat_idx
            }));
        }

        let mesh_idx = meshes.len();
        meshes.push(serde_json::json!({
            "name": name,
            "primitives": primitives
        }));

        let node_idx = nodes.len();
        nodes.push(serde_json::json!({
            "name": format!("{}_{}", name, idx),
            "mesh": mesh_idx
        }));
        scene_nodes.push(node_idx);
    }

    while bin.len() % 4 != 0 {
        bin.push(0);
    }

    let gltf = serde_json::json!({
        "asset": { "version": "2.0", "generator": "vsdbox-geom 0.2" },
        "scene": 0,
        "scenes": [{ "nodes": scene_nodes }],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": accessors,
        "bufferViews": buffer_views,
        "buffers": [{ "byteLength": bin.len() }]
    });

    let mut json_bytes = serde_json::to_vec(&gltf).unwrap_or_default();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total_len as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E4942u32.to_le_bytes());
    out.extend_from_slice(&bin);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitives_are_watertight_with_expected_volume() {
        let b = GeomMesh::make_box(2.0, 3.0, 4.0);
        assert!(b.is_watertight());
        assert!((b.volume() - 24.0).abs() < 1e-3);

        let c = GeomMesh::make_cylinder(1.0, 2.0, 32);
        assert!(c.is_watertight());
        assert!((c.volume() - 2.0 * PI).abs() < 0.15);

        let s = GeomMesh::make_sphere(1.0, 24);
        assert!(s.is_watertight());
        assert!((s.volume() - (4.0 / 3.0) * PI).abs() < 0.25);

        let k = GeomMesh::make_cone(1.0, 3.0, 24);
        assert!(k.is_watertight());
        assert!((k.volume() - PI).abs() < 0.15);
    }

    #[test]
    fn advanced_primitives_torus_extrude_revolve_tube_are_watertight() {
        // Torus: V = 2 * pi^2 * R * r^2
        let t = GeomMesh::make_torus(2.0, 0.5, 32, 16);
        assert!(t.is_watertight(), "torus must be watertight");
        let expected_torus = 2.0 * PI * PI * 2.0 * 0.25;
        assert!((t.volume() - expected_torus).abs() < 0.6);

        // Concave L-shape extrude: area = 3.0, height = 2.0 -> volume = 6.0
        let l_shape = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0], [1.0, 2.0], [0.0, 2.0]];
        let ex = GeomMesh::make_extrude(&l_shape, 2.0);
        assert!(ex.is_watertight(), "extrude must be watertight");
        assert!((ex.volume() - 6.0).abs() < 1e-3);

        // Revolve cylinder profile: r = 1.0 from y = -1 to +1 -> V = 2*pi
        let rev = GeomMesh::make_revolve(&[[1.0, -1.0], [1.0, 1.0]], 32);
        assert!(rev.is_watertight(), "revolve must be watertight");
        assert!((rev.volume() - 2.0 * PI).abs() < 0.15);

        // Tube along 3D arch
        let arch = [[-2.0, 0.0, 0.0], [-1.0, 2.0, 0.0], [1.0, 2.0, 0.0], [2.0, 0.0, 0.0]];
        let tb = GeomMesh::make_tube(&arch, 0.25, 12);
        assert!(tb.is_watertight(), "tube must be watertight");
        assert!(tb.volume() > 0.8);
    }

    #[test]
    fn exact_csg_subtract_and_intersect_slice_volumes_accurately() {
        // 2x2x2 cube (vol=8) minus 1x3x1 shaft (cuts 1x2x1 = 2) -> vol = 6.0
        let mut cube = GeomMesh::make_box(2.0, 2.0, 2.0);
        let shaft = GeomMesh::make_box(1.0, 3.0, 1.0);
        cube.csg_subtract(&shaft);
        assert!(cube.is_watertight(), "CSG subtract must be strictly watertight");
        assert!((cube.volume() - 6.0).abs() < 0.05, "got vol {}", cube.volume());

        // 2x2x2 cube intersected with shifted 2x2x2 cube at x=+1 -> 1x2x2 overlap (vol=4.0)
        let mut a = GeomMesh::make_box(2.0, 2.0, 2.0);
        let mut b = GeomMesh::make_box(2.0, 2.0, 2.0);
        b.translate(1.0, 0.0, 0.0);
        a.csg_intersect(&b);
        assert!(a.is_watertight(), "CSG intersect must be strictly watertight");
        assert!((a.volume() - 4.0).abs() < 0.05, "got vol {}", a.volume());
    }

    #[test]
    fn multimaterial_preserved_across_merge() {
        let mut body = GeomMesh::make_box(2.0, 1.0, 2.0);
        let mut strip = GeomMesh::make_box(2.0, 0.1, 0.2);
        strip.translate(0.0, 0.5, 0.0);
        strip.apply_material(Material {
            color: [0.0, 1.0, 1.0],
            emissive: 1.0,
            ..Default::default()
        });
        body.merge_with(&strip, "add");
        body.apply_material(Material {
            color: [0.1, 0.1, 0.2],
            metallic: 0.8,
            ..Default::default()
        });
        assert_eq!(body.materials.len(), 2);
        assert_eq!(body.tri_material(0).metallic, 0.8);
        assert_eq!(body.tri_material(body.triangles.len() - 1).emissive, 1.0);
    }

    #[test]
    fn glb_export_has_valid_magic() {
        let b = GeomMesh::make_box(1.0, 1.0, 1.0);
        let glb = export_scene_glb(&[("cube", &b)]);
        assert_eq!(&glb[0..4], b"glTF");
    }

    #[test]
    fn primitives_2d_are_watertight_with_expected_volume() {
        let r = GeomMesh::make_rect(4.0, 2.0, 0.5);
        assert!(r.is_watertight());
        assert!((r.volume() - 4.0).abs() < 1e-3);

        let c = GeomMesh::make_circle(1.0, 32, 0.5);
        assert!(c.is_watertight());
        assert!((c.volume() - 0.5 * PI).abs() < 0.05);

        let cap = GeomMesh::make_capsule2d(0.5, 2.0, 16, 0.4);
        assert!(cap.is_watertight());
        // Area = pi*r^2 + 2*r*(h - 2r) = pi*0.25 + 1.0*1.0 ≈ 1.7854; * 0.4 ≈ 0.714
        let expected_cap = (PI * 0.25 + 1.0) * 0.4;
        assert!((cap.volume() - expected_cap).abs() < 0.04, "got {}", cap.volume());

        // Concave arrow polygon in XY plane (area = 3.0, depth = 0.5 -> vol = 1.5)
        let l_xy = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0], [1.0, 2.0], [0.0, 2.0]];
        let p = GeomMesh::make_poly_xy(&l_xy, 0.5);
        assert!(p.is_watertight());
        assert!((p.volume() - 1.5).abs() < 1e-3);
    }

    #[test]
    fn terrain_is_watertight_and_autosmooth_preserves_box_edges() {
        let t = GeomMesh::make_terrain(24.0, 24.0, 42, 2.5, 0.12, 16);
        assert!(t.is_watertight(), "terrain slab must be strictly watertight");
        assert!(t.volume() > 100.0, "expected positive terrain slab volume, got {}", t.volume());

        // Auto-smooth on a cube (90 deg edges > 42 deg) keeps exact axis-aligned face normals
        let b = GeomMesh::make_box(2.0, 2.0, 2.0);
        let bn = b.compute_vertex_normals();
        assert_eq!(bn.len(), b.triangles.len() * 3);
        for n in &bn {
            let max_axis = n[0].abs().max(n[1].abs()).max(n[2].abs());
            assert!(max_axis > 0.999, "box edge should stay sharp, got {:?}", n);
        }

        // Auto-smooth on a sphere smoothly averages adjacent faces so vertex normals align radially
        let s = GeomMesh::make_sphere(1.0, 16);
        let sn = s.compute_vertex_normals();
        assert_eq!(sn.len(), s.triangles.len() * 3);
        let mut radial_dot_sum = 0.0f32;
        for (ti, &[i0, i1, i2]) in s.triangles.iter().enumerate() {
            for (ci, idx) in [i0, i1, i2].into_iter().enumerate() {
                let p = s.positions[idx as usize];
                let n = sn[ti * 3 + ci];
                radial_dot_sum += p[0] * n[0] + p[1] * n[1] + p[2] * n[2];
            }
        }
        let avg_dot = radial_dot_sum / (sn.len() as f32);
        assert!(avg_dot > 0.98, "sphere smooth normals should align radially, got {}", avg_dot);
    }
}

fn terrain_hash2(x: i32, y: i32) -> f32 {
    let mut n = (x.wrapping_mul(374761393))
        .wrapping_add(y.wrapping_mul(668265263)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    n ^= n >> 16;
    (n as f32) / (u32::MAX as f32)
}

fn terrain_noise_2d(x: f32, y: f32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = terrain_hash2(ix, iy);
    let b = terrain_hash2(ix + 1, iy);
    let c = terrain_hash2(ix, iy + 1);
    let d = terrain_hash2(ix + 1, iy + 1);
    let top = a + (b - a) * ux;
    let bot = c + (d - c) * ux;
    top + (bot - top) * uy
}
