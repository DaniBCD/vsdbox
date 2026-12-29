use crate::{GeomMesh, Material};
use std::collections::HashMap;

const EPS: f64 = 1e-5;

#[derive(Debug, Clone, Copy)]
struct D3(f64, f64, f64);

impl D3 {
    #[inline]
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self(self.0 - o.0, self.1 - o.1, self.2 - o.2)
    }
    #[inline]
    fn mul(self, s: f64) -> Self {
        Self(self.0 * s, self.1 * s, self.2 * s)
    }
    #[inline]
    fn dot(self, o: Self) -> f64 {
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
    fn len(self) -> f64 {
        self.dot(self).sqrt()
    }
    #[inline]
    fn lerp(self, o: Self, t: f64) -> Self {
        self.add(o.sub(self).mul(t))
    }
}

#[derive(Debug, Clone, Copy)]
struct Plane {
    normal: D3,
    w: f64,
}

impl Plane {
    fn from_points(a: D3, b: D3, c: D3) -> Option<Self> {
        let n = b.sub(a).cross(c.sub(a));
        let l = n.len();
        if l < 1e-10 {
            return None;
        }
        let normal = n.mul(1.0 / l);
        Some(Self {
            normal,
            w: normal.dot(a),
        })
    }

    fn flip(&mut self) {
        self.normal = self.normal.mul(-1.0);
        self.w = -self.w;
    }

    fn split_polygon(
        &self,
        poly: &Polygon,
        coplanar: Option<&mut Vec<Polygon>>,
        front: &mut Vec<Polygon>,
        back: &mut Vec<Polygon>,
    ) {
        const COPLANAR: u8 = 0;
        const FRONT: u8 = 1;
        const BACK: u8 = 2;
        const SPANNING: u8 = 3;

        let mut poly_type: u8 = 0;
        let mut types = Vec::with_capacity(poly.verts.len());
        for &v in &poly.verts {
            let t = self.normal.dot(v) - self.w;
            let ty = if t < -EPS {
                BACK
            } else if t > EPS {
                FRONT
            } else {
                COPLANAR
            };
            poly_type |= ty;
            types.push(ty);
        }

        match poly_type {
            COPLANAR => {
                if let Some(cp) = coplanar {
                    cp.push(poly.clone());
                } else if self.normal.dot(poly.plane.normal) > 0.0 {
                    front.push(poly.clone());
                } else {
                    back.push(poly.clone());
                }
            }
            FRONT => front.push(poly.clone()),
            BACK => back.push(poly.clone()),
            SPANNING => {
                let mut f_verts: Vec<D3> = Vec::new();
                let mut b_verts: Vec<D3> = Vec::new();
                let n = poly.verts.len();
                for i in 0..n {
                    let j = (i + 1) % n;
                    let ti = types[i];
                    let tj = types[j];
                    let vi = poly.verts[i];
                    let vj = poly.verts[j];
                    if ti != BACK {
                        f_verts.push(vi);
                    }
                    if ti != FRONT {
                        b_verts.push(vi);
                    }
                    if (ti | tj) == SPANNING {
                        let denom = self.normal.dot(vj.sub(vi));
                        if denom.abs() > 1e-12 {
                            let t = ((self.w - self.normal.dot(vi)) / denom).clamp(0.0, 1.0);
                            let mid = vi.lerp(vj, t);
                            f_verts.push(mid);
                            b_verts.push(mid);
                        }
                    }
                }
                if f_verts.len() >= 3 {
                    front.push(Polygon {
                        verts: f_verts,
                        plane: poly.plane,
                        mat_idx: poly.mat_idx,
                    });
                }
                if b_verts.len() >= 3 {
                    back.push(Polygon {
                        verts: b_verts,
                        plane: poly.plane,
                        mat_idx: poly.mat_idx,
                    });
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone)]
struct Polygon {
    verts: Vec<D3>,
    plane: Plane,
    mat_idx: u16,
}

impl Polygon {
    fn flip(&mut self) {
        self.verts.reverse();
        self.plane.flip();
    }
}

#[derive(Debug, Clone)]
struct BspNode {
    plane: Option<Plane>,
    front: Option<Box<BspNode>>,
    back: Option<Box<BspNode>>,
    polygons: Vec<Polygon>,
}

impl BspNode {
    fn new() -> Self {
        Self {
            plane: None,
            front: None,
            back: None,
            polygons: Vec::new(),
        }
    }

    fn from_polygons(polygons: Vec<Polygon>) -> Self {
        let mut node = Self::new();
        node.build(polygons, 0);
        node
    }

    fn invert(&mut self) {
        for p in &mut self.polygons {
            p.flip();
        }
        if let Some(pl) = &mut self.plane {
            pl.flip();
        }
        if let Some(f) = &mut self.front {
            f.invert();
        }
        if let Some(b) = &mut self.back {
            b.invert();
        }
        std::mem::swap(&mut self.front, &mut self.back);
    }

    fn clip_polygons(&self, polygons: Vec<Polygon>) -> Vec<Polygon> {
        let Some(plane) = self.plane else {
            return polygons;
        };
        let mut front = Vec::new();
        let mut back = Vec::new();
        for p in &polygons {
            plane.split_polygon(p, None, &mut front, &mut back);
        }
        if let Some(f) = &self.front {
            front = f.clip_polygons(front);
        }
        if let Some(b) = &self.back {
            back = b.clip_polygons(back);
        } else {
            back.clear();
        }
        front.extend(back);
        front
    }

    fn clip_to(&mut self, other: &BspNode) {
        let polys = std::mem::take(&mut self.polygons);
        self.polygons = other.clip_polygons(polys);
        if let Some(f) = &mut self.front {
            f.clip_to(other);
        }
        if let Some(b) = &mut self.back {
            b.clip_to(other);
        }
    }

    fn all_polygons(&self, out: &mut Vec<Polygon>) {
        out.extend(self.polygons.iter().cloned());
        if let Some(f) = &self.front {
            f.all_polygons(out);
        }
        if let Some(b) = &self.back {
            b.all_polygons(out);
        }
    }

    fn build(&mut self, polygons: Vec<Polygon>, depth: usize) {
        if polygons.is_empty() {
            return;
        }
        // Prevent pathological recursion depth on degenerate curved geometry
        if depth > 64 {
            self.polygons.extend(polygons);
            return;
        }
        if self.plane.is_none() {
            let split_idx = choose_split_plane(&polygons);
            self.plane = Some(polygons[split_idx].plane);
        }
        let plane = self.plane.unwrap();
        let mut front = Vec::new();
        let mut back = Vec::new();
        for p in &polygons {
            plane.split_polygon(p, Some(&mut self.polygons), &mut front, &mut back);
        }
        if !front.is_empty() {
            if self.front.is_none() {
                self.front = Some(Box::new(BspNode::new()));
            }
            self.front.as_mut().unwrap().build(front, depth + 1);
        }
        if !back.is_empty() {
            if self.back.is_none() {
                self.back = Some(Box::new(BspNode::new()));
            }
            self.back.as_mut().unwrap().build(back, depth + 1);
        }
    }
}

/// Deterministic balanced split-plane selector sampling up to 8 candidates.
fn choose_split_plane(polygons: &[Polygon]) -> usize {
    let n = polygons.len();
    if n <= 4 {
        return 0;
    }
    let sample_count = n.min(8);
    let step = (n / sample_count).max(1);
    let mut best_idx = 0usize;
    let mut best_score = usize::MAX;
    let test_step = (n / 32).max(1);

    for k in 0..sample_count {
        let cand_idx = (k * step) % n;
        let pl = polygons[cand_idx].plane;
        let mut f_cnt = 0usize;
        let mut b_cnt = 0usize;
        let mut splits = 0usize;
        let mut idx = 0;
        while idx < n {
            let p = &polygons[idx];
            let mut has_f = false;
            let mut has_b = false;
            for &v in &p.verts {
                let d = pl.normal.dot(v) - pl.w;
                if d > EPS {
                    has_f = true;
                } else if d < -EPS {
                    has_b = true;
                }
            }
            if has_f && has_b {
                splits += 1;
            } else if has_f {
                f_cnt += 1;
            } else if has_b {
                b_cnt += 1;
            }
            idx += test_step;
        }
        let balance = f_cnt.abs_diff(b_cnt);
        let score = balance + splits * 3;
        if score < best_score {
            best_score = score;
            best_idx = cand_idx;
        }
    }
    best_idx
}

fn mesh_to_polygons(mesh: &GeomMesh, mat_remap: &[u16]) -> Vec<Polygon> {
    let mut polys = Vec::with_capacity(mesh.triangles.len());
    for (ti, &[i0, i1, i2]) in mesh.triangles.iter().enumerate() {
        let p0 = mesh.positions[i0 as usize];
        let p1 = mesh.positions[i1 as usize];
        let p2 = mesh.positions[i2 as usize];
        let a = D3(p0[0] as f64, p0[1] as f64, p0[2] as f64);
        let b = D3(p1[0] as f64, p1[1] as f64, p1[2] as f64);
        let c = D3(p2[0] as f64, p2[1] as f64, p2[2] as f64);
        if let Some(plane) = Plane::from_points(a, b, c) {
            let local_m = mesh.tri_materials.get(ti).copied().unwrap_or(0) as usize;
            let mat_idx = mat_remap.get(local_m).copied().unwrap_or(0);
            polys.push(Polygon {
                verts: vec![a, b, c],
                plane,
                mat_idx,
            });
        }
    }
    polys
}

fn polygons_to_mesh(polys: &[Polygon], materials: Vec<Material>) -> GeomMesh {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let mut tri_materials: Vec<u16> = Vec::new();
    let mut weld: HashMap<(i64, i64, i64), u32> = HashMap::new();

    let mut get_vert = |v: D3| -> u32 {
        let key = (
            (v.0 * 100_000.0).round() as i64,
            (v.1 * 100_000.0).round() as i64,
            (v.2 * 100_000.0).round() as i64,
        );
        if let Some(&idx) = weld.get(&key) {
            idx
        } else {
            let idx = positions.len() as u32;
            positions.push([v.0 as f32, v.1 as f32, v.2 as f32]);
            weld.insert(key, idx);
            idx
        }
    };

    for poly in polys {
        if poly.verts.len() < 3 {
            continue;
        }
        let i0 = get_vert(poly.verts[0]);
        for k in 1..(poly.verts.len() - 1) {
            let i1 = get_vert(poly.verts[k]);
            let i2 = get_vert(poly.verts[k + 1]);
            if i0 == i1 || i1 == i2 || i2 == i0 {
                continue;
            }
            // Skip degenerate sliver triangles
            let a = poly.verts[0];
            let b = poly.verts[k];
            let c = poly.verts[k + 1];
            if b.sub(a).cross(c.sub(a)).len() < 1e-10 {
                continue;
            }
            triangles.push([i0, i1, i2]);
            tri_materials.push(poly.mat_idx);
        }
    }

    resolve_t_junctions(&positions, &mut triangles, &mut tri_materials);

    let primary = materials.first().cloned().unwrap_or_default();
    GeomMesh {
        skin: None,
        positions,
        triangles,
        normals: Vec::new(),
        uvs: Vec::new(),
        material: primary,
        materials,
        tri_materials,
        has_explicit_mat: true,
        smooth_angle_deg: 42.0,
        is_plane: false,
        warnings: Vec::new(),
    }
}

/// Eliminate T-junctions by splitting any triangle edge that passes through another welded vertex.
fn resolve_t_junctions(
    positions: &[[f32; 3]],
    triangles: &mut Vec<[u32; 3]>,
    tri_materials: &mut Vec<u16>,
) {
    // Quantize positions in f64 for exact collinearity tests
    let pts: Vec<D3> = positions
        .iter()
        .map(|p| D3(p[0] as f64, p[1] as f64, p[2] as f64))
        .collect();
    if pts.len() > 4096 {
        return;
    }

    for _pass in 0..8 {
        let mut changed = false;
        let mut next_tris = Vec::with_capacity(triangles.len());
        let mut next_mats = Vec::with_capacity(tri_materials.len());

        for (ti, &[a, b, c]) in triangles.iter().enumerate() {
            let mat = tri_materials.get(ti).copied().unwrap_or(0);
            let edges = [(a, b, c), (b, c, a), (c, a, b)];
            let mut split: Option<(u32, u32, u32, u32)> = None;

            'edge_loop: for (u, v, opp) in edges {
                let pu = pts[u as usize];
                let pv = pts[v as usize];
                let d = pv.sub(pu);
                let len_sq = d.dot(d);
                if len_sq < 1e-10 {
                    continue;
                }
                let inv_len_sq = 1.0 / len_sq;
                let min_x = pu.0.min(pv.0) - 1e-3;
                let max_x = pu.0.max(pv.0) + 1e-3;
                let min_y = pu.1.min(pv.1) - 1e-3;
                let max_y = pu.1.max(pv.1) + 1e-3;
                let min_z = pu.2.min(pv.2) - 1e-3;
                let max_z = pu.2.max(pv.2) + 1e-3;

                for (wi, &pw) in pts.iter().enumerate() {
                    let w = wi as u32;
                    if w == a || w == b || w == c {
                        continue;
                    }
                    if pw.0 < min_x || pw.0 > max_x || pw.1 < min_y || pw.1 > max_y || pw.2 < min_z || pw.2 > max_z {
                        continue;
                    }
                    let rel = pw.sub(pu);
                    let t = rel.dot(d) * inv_len_sq;
                    if t <= 1e-4 || t >= 1.0 - 1e-4 {
                        continue;
                    }
                    let proj = pu.add(d.mul(t));
                    let err_sq = pw.sub(proj).dot(pw.sub(proj));
                    if err_sq < 1e-8 {
                        split = Some((u, v, opp, w));
                        break 'edge_loop;
                    }
                }
            }

            if let Some((u, v, opp, w)) = split {
                next_tris.push([u, w, opp]);
                next_mats.push(mat);
                next_tris.push([w, v, opp]);
                next_mats.push(mat);
                changed = true;
            } else {
                next_tris.push([a, b, c]);
                next_mats.push(mat);
            }
        }

        *triangles = next_tris;
        *tri_materials = next_mats;
        if !changed {
            break;
        }
    }
}

fn build_combined_palette(a: &GeomMesh, b: &GeomMesh) -> (Vec<Material>, Vec<u16>, Vec<u16>) {
    let mut palette = if a.materials.is_empty() {
        vec![a.material.clone()]
    } else {
        a.materials.clone()
    };
    let a_remap: Vec<u16> = (0..palette.len() as u16).collect();
    let b_mats = if b.materials.is_empty() {
        vec![b.material.clone()]
    } else {
        b.materials.clone()
    };
    let mut b_remap = Vec::with_capacity(b_mats.len());
    for m in &b_mats {
        // If `b` has no explicit material, inherit target's primary material for cut faces
        let eff = if !b.has_explicit_mat {
            &palette[0]
        } else {
            m
        };
        if let Some(pos) = palette.iter().position(|x| x == eff) {
            b_remap.push(pos as u16);
        } else {
            let idx = palette.len() as u16;
            palette.push(eff.clone());
            b_remap.push(idx);
        }
    }
    (palette, a_remap, b_remap)
}

/// Exact CSG subtraction (`target - tool`) via deterministic `f64` BSP tree slicing.
pub fn csg_subtract(target: &GeomMesh, tool: &GeomMesh) -> GeomMesh {
    let (palette, a_remap, b_remap) = build_combined_palette(target, tool);
    let mut a = BspNode::from_polygons(mesh_to_polygons(target, &a_remap));
    let mut b = BspNode::from_polygons(mesh_to_polygons(tool, &b_remap));
    a.invert();
    a.clip_to(&b);
    b.clip_to(&a);
    b.invert();
    b.clip_to(&a);
    b.invert();
    let mut b_polys = Vec::new();
    b.all_polygons(&mut b_polys);
    a.build(b_polys, 0);
    a.invert();
    let mut out = Vec::new();
    a.all_polygons(&mut out);
    let mut res = polygons_to_mesh(&out, palette);
    res.has_explicit_mat = target.has_explicit_mat || tool.has_explicit_mat;
    res
}

/// Exact CSG intersection (`target ∩ tool`) via deterministic `f64` BSP tree slicing.
pub fn csg_intersect(target: &GeomMesh, tool: &GeomMesh) -> GeomMesh {
    let (palette, a_remap, b_remap) = build_combined_palette(target, tool);
    let mut a = BspNode::from_polygons(mesh_to_polygons(target, &a_remap));
    let mut b = BspNode::from_polygons(mesh_to_polygons(tool, &b_remap));
    a.invert();
    b.clip_to(&a);
    b.invert();
    a.clip_to(&b);
    b.clip_to(&a);
    let mut b_polys = Vec::new();
    b.all_polygons(&mut b_polys);
    a.build(b_polys, 0);
    a.invert();
    let mut out = Vec::new();
    a.all_polygons(&mut out);
    let mut res = polygons_to_mesh(&out, palette);
    res.has_explicit_mat = target.has_explicit_mat || tool.has_explicit_mat;
    res
}

/// Exact CSG union (`target ∪ tool`) via deterministic `f64` BSP tree slicing.
pub fn csg_union(target: &GeomMesh, tool: &GeomMesh) -> GeomMesh {
    let (palette, a_remap, b_remap) = build_combined_palette(target, tool);
    let mut a = BspNode::from_polygons(mesh_to_polygons(target, &a_remap));
    let mut b = BspNode::from_polygons(mesh_to_polygons(tool, &b_remap));
    a.clip_to(&b);
    b.clip_to(&a);
    b.invert();
    b.clip_to(&a);
    b.invert();
    let mut b_polys = Vec::new();
    b.all_polygons(&mut b_polys);
    a.build(b_polys, 0);
    let mut out = Vec::new();
    a.all_polygons(&mut out);
    let mut res = polygons_to_mesh(&out, palette);
    res.has_explicit_mat = target.has_explicit_mat || tool.has_explicit_mat;
    res
}
