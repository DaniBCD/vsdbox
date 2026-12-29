//! Skeletal animation imported from `.glb` (skins, `JOINTS_0`/`WEIGHTS_0`, TRS clips).
//! Purely visual: collision, checks and `state_hash` always use the rest-pose `GeomMesh`.
//! The CPU renderer and the Bevy client both pose the skeleton through this module.

use crate::glb::{mat3_normal_matrix, mat3_transform_normal, mat4_identity, mat4_mul, mat4_transform_point, trs_matrix};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkinNode {
    pub parent: Option<usize>,
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
    /// Authored `matrix` nodes cannot be animated (glTF 2.0), so it is kept verbatim.
    pub matrix: Option<[f32; 16]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelPath {
    Translation,
    Rotation,
    Scale,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Channel {
    pub node: usize,
    pub path: ChannelPath,
    pub step: bool,
    pub times: Vec<f32>,
    pub values: Vec<[f32; 4]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Clip {
    pub name: String,
    pub duration: f32,
    pub channels: Vec<Channel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkinData {
    pub nodes: Vec<SkinNode>,
    /// Node index driven by each joint.
    pub joints: Vec<usize>,
    pub inverse_bind: Vec<[f32; 16]>,
    pub clips: Vec<Clip>,
    /// Vertex data in bind space (same order as `GeomMesh::positions`).
    pub bind_positions: Vec<[f32; 3]>,
    pub bind_normals: Vec<[f32; 3]>,
    pub vertex_joints: Vec<[u16; 4]>,
    pub vertex_weights: Vec<[f32; 4]>,
    /// Model transform accumulated from pipe ops (`translate` / `rotate` / `scale`).
    pub transform: [f32; 16],
}

impl SkinData {
    /// Compose an affine point mapping after the current model transform.
    pub fn apply_affine(&mut self, f: impl Fn([f32; 3]) -> [f32; 3]) {
        let o = f([0.0; 3]);
        let mut m = mat4_identity();
        for axis in 0..3 {
            let mut e = [0.0; 3];
            e[axis] = 1.0;
            let v = f(e);
            for row in 0..3 {
                m[axis * 4 + row] = v[row] - o[row];
            }
        }
        m[12..15].copy_from_slice(&o);
        self.transform = mat4_mul(m, self.transform);
    }

    /// Find a clip by name (case-insensitive, also matching `Armature|Name` exports).
    pub fn find_clip(&self, name: &str) -> Option<usize> {
        let want = name.to_ascii_lowercase();
        let short = |c: &Clip| c.name.rsplit('|').next().unwrap_or("").to_ascii_lowercase();
        self.clips
            .iter()
            .position(|c| c.name.to_ascii_lowercase() == want)
            .or_else(|| self.clips.iter().position(|c| short(c) == want))
    }

    /// Pick `(clip, time)`: a running `play_anim` wins, otherwise `idle` / `walk` / `run` by speed.
    pub fn select_clip(&self, action: Option<(&str, f32)>, speed: f32, t_secs: f32) -> Option<(usize, f32)> {
        if let Some((name, age)) = action {
            if let Some(i) = self.find_clip(name) {
                if age <= self.clips[i].duration {
                    return Some((i, age));
                }
            }
        }
        let wanted: &[&str] = if speed < 0.3 {
            &["idle"]
        } else if speed < 4.0 {
            &["walk", "run"]
        } else {
            &["run", "walk"]
        };
        let i = wanted.iter().find_map(|n| self.find_clip(n))?;
        let d = self.clips[i].duration;
        Some((i, if d > 0.0 { t_secs.rem_euclid(d) } else { 0.0 }))
    }

    /// Model-space matrix of every joint (without the inverse bind matrix). `None` = rest pose.
    pub fn joint_globals(&self, sample: Option<(usize, f32)>) -> Vec<[f32; 16]> {
        let mut trs: Vec<([f32; 3], [f32; 4], [f32; 3])> = self
            .nodes
            .iter()
            .map(|n| (n.translation, n.rotation, n.scale))
            .collect();
        if let Some((clip, t)) = sample {
            for ch in &self.clips[clip].channels {
                let v = sample_channel(ch, t);
                let Some(slot) = trs.get_mut(ch.node) else { continue };
                match ch.path {
                    ChannelPath::Translation => slot.0 = [v[0], v[1], v[2]],
                    ChannelPath::Rotation => slot.1 = v,
                    ChannelPath::Scale => slot.2 = [v[0], v[1], v[2]],
                }
            }
        }
        let locals: Vec<[f32; 16]> = self
            .nodes
            .iter()
            .zip(&trs)
            .map(|(n, (t, r, s))| n.matrix.unwrap_or_else(|| trs_matrix(*t, *r, *s)))
            .collect();
        self.joints
            .iter()
            .map(|&j| {
                let mut m = locals[j];
                let mut cur = self.nodes[j].parent;
                // Bounded walk: a malformed file with a parent cycle must not hang.
                for _ in 0..self.nodes.len() {
                    let Some(p) = cur else { break };
                    m = mat4_mul(locals[p], m);
                    cur = self.nodes[p].parent;
                }
                mat4_mul(self.transform, m)
            })
            .collect()
    }

    /// Linear blend skinning: posed `(positions, normals)`.
    pub fn skin(&self, sample: Option<(usize, f32)>) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
        let mats: Vec<[f32; 16]> = self
            .joint_globals(sample)
            .iter()
            .zip(&self.inverse_bind)
            .map(|(g, ibm)| mat4_mul(*g, *ibm))
            .collect();
        let mut positions = Vec::with_capacity(self.bind_positions.len());
        let mut normals = Vec::with_capacity(self.bind_normals.len());
        for (v, p) in self.bind_positions.iter().enumerate() {
            let mut m = [0.0f32; 16];
            for k in 0..4 {
                let w = self.vertex_weights[v][k];
                if w > 0.0 {
                    let jm = &mats[self.vertex_joints[v][k] as usize];
                    for i in 0..16 {
                        m[i] += jm[i] * w;
                    }
                }
            }
            positions.push(mat4_transform_point(m, *p));
            if let Some(n) = self.bind_normals.get(v) {
                normals.push(mat3_transform_normal(mat3_normal_matrix(m), *n));
            }
        }
        (positions, normals)
    }
}

fn sample_channel(ch: &Channel, t: f32) -> [f32; 4] {
    let n = ch.times.len();
    let next = ch.times.partition_point(|&k| k <= t);
    if next == 0 {
        return ch.values[0];
    }
    if next >= n || ch.step {
        return ch.values[next.min(n) - 1];
    }
    let (t0, t1) = (ch.times[next - 1], ch.times[next]);
    let u = ((t - t0) / (t1 - t0).max(1e-6)).clamp(0.0, 1.0);
    let a = ch.values[next - 1];
    let mut b = ch.values[next];
    let (mut wa, mut wb) = (1.0 - u, u);
    if ch.path == ChannelPath::Rotation {
        let mut dot: f32 = (0..4).map(|i| a[i] * b[i]).sum();
        if dot < 0.0 {
            dot = -dot;
            b = [-b[0], -b[1], -b[2], -b[3]];
        }
        if dot < 0.9995 {
            let th = dot.acos();
            wa = ((1.0 - u) * th).sin() / th.sin();
            wb = (u * th).sin() / th.sin();
        }
    }
    let mut out = [0.0; 4];
    for i in 0..4 {
        out[i] = a[i] * wa + b[i] * wb;
    }
    if ch.path == ChannelPath::Rotation {
        let len = out.iter().map(|c| c * c).sum::<f32>().sqrt().max(1e-6);
        out.iter_mut().for_each(|c| *c /= len);
    }
    out
}
