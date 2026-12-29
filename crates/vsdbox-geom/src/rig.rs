//! Articulated procedural character rig builder and deterministic procedural locomotion evaluator.
//! Shared by both `vsdbox-render` (CPU/GIFs) and `vsdbox-client` (Bevy 0.20) so characters look
//! sculpted, expressive, and alive everywhere without touching physics or `state_hash`.

use crate::{GeomMesh, Material, SurfacePattern};
use serde::{Deserialize, Serialize};

/// Configuration for a declarative `character(...)` articulated rig.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CharacterRigConfig {
    /// Preset silhouette: `"adventurer" | "tactical" | "cyber" | "knight" | "mech" | "stylized_2d"`
    pub style: String,
    pub primary: [f32; 3],
    pub secondary: [f32; 3],
    pub accent: [f32; 3],
    /// Handheld item on right arm: `"none" | "rifle" | "blaster" | "sword" | "staff"`
    pub weapon: String,
    /// Back accessory on torso: `"none" | "backpack" | "cape" | "jetpack"`
    pub pack: String,
    /// Overall height scale (`1.0` => ~1.72m tall, centered at `y = 0.0` so feet touch `y = -0.86`).
    pub scale: f32,
}

impl CharacterRigConfig {
    /// Build a curated default palette/equipment config for a named style.
    pub fn from_style(style: &str) -> Self {
        match style.to_ascii_lowercase().as_str() {
            "tactical" | "soldier" | "ct" => Self {
                style: "tactical".to_string(),
                primary: [0.22, 0.34, 0.48],
                secondary: [0.16, 0.19, 0.24],
                accent: [0.22, 0.86, 0.98],
                weapon: "rifle".to_string(),
                pack: "backpack".to_string(),
                scale: 1.0,
            },
            "cyber" | "runner" | "scifi" => Self {
                style: "cyber".to_string(),
                primary: [0.12, 0.16, 0.26],
                secondary: [0.24, 0.28, 0.38],
                accent: [0.18, 0.94, 1.0],
                weapon: "blaster".to_string(),
                pack: "jetpack".to_string(),
                scale: 1.0,
            },
            "knight" | "paladin" => Self {
                style: "knight".to_string(),
                primary: [0.76, 0.80, 0.86],
                secondary: [0.28, 0.30, 0.36],
                accent: [0.95, 0.72, 0.20],
                weapon: "sword".to_string(),
                pack: "cape".to_string(),
                scale: 1.0,
            },
            "mech" | "robot" | "heavy" => Self {
                style: "mech".to_string(),
                primary: [0.44, 0.48, 0.54],
                secondary: [0.20, 0.22, 0.26],
                accent: [1.0, 0.48, 0.16],
                weapon: "blaster".to_string(),
                pack: "jetpack".to_string(),
                scale: 1.08,
            },
            "stylized_2d" | "hero2d" | "chibi" => Self {
                style: "stylized_2d".to_string(),
                primary: [0.16, 0.68, 0.92],
                secondary: [0.18, 0.24, 0.36],
                accent: [1.0, 0.84, 0.32],
                weapon: "none".to_string(),
                pack: "cape".to_string(),
                scale: 0.92,
            },
            _ => Self {
                // "adventurer"
                style: "adventurer".to_string(),
                primary: [0.10, 0.58, 0.48],
                secondary: [0.22, 0.26, 0.34],
                accent: [0.24, 0.92, 1.0],
                weapon: "blaster".to_string(),
                pack: "backpack".to_string(),
                scale: 1.0,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LimbKind {
    Torso,
    Head,
    LeftArm,
    RightArm,
    LeftLeg,
    RightLeg,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RigLimb {
    pub kind: LimbKind,
    /// Pivot position in character-local space (meters, relative to character center `y = 0`).
    pub pivot: [f32; 3],
    /// Limb geometry expressed relative to its own `pivot` `(0, 0, 0)`.
    pub mesh: GeomMesh,
}

/// Complete multi-limb articulated character asset ready for both CPU and GPU rendering.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CharacterRig {
    pub config: CharacterRigConfig,
    pub limbs: Vec<RigLimb>,
}

impl CharacterRig {
    /// Generate a sculpted multi-limb articulated humanoid rig from `CharacterRigConfig`.
    /// Feet rest near `y = -0.84 * scale`, crown near `y = +0.86 * scale`, facing `-Z`.
    pub fn build(cfg: &CharacterRigConfig) -> Self {
        let s = cfg.scale.clamp(0.35, 3.0);
        let style = cfg.style.to_ascii_lowercase();
        let is_mech = style == "mech";
        let is_chibi = style == "stylized_2d";
        let is_knight = style == "knight";
        let is_tactical = style == "tactical";

        let primary_mat = Material {
            color: cfg.primary,
            metallic: if is_knight || is_mech { 0.72 } else { 0.35 },
            roughness: if is_knight { 0.22 } else { 0.34 },
            clearcoat: if is_knight || style == "cyber" || style == "adventurer" {
                0.85
            } else {
                0.35
            },
            pattern: if is_mech {
                SurfacePattern::BrushedMetal
            } else if style == "cyber" {
                SurfacePattern::Carbon
            } else {
                SurfacePattern::Solid
            },
            pattern_scale: 2.0,
            ..Default::default()
        };
        let secondary_mat = Material {
            color: cfg.secondary,
            metallic: 0.25,
            roughness: 0.56,
            clearcoat: 0.15,
            ..Default::default()
        };
        let dark_gear_mat = Material {
            color: [0.14, 0.16, 0.20],
            metallic: 0.65,
            roughness: 0.38,
            ..Default::default()
        };
        let accent_glow_mat = Material {
            color: cfg.accent,
            metallic: 0.2,
            roughness: 0.12,
            clearcoat: 1.0,
            emissive: 1.25,
            ..Default::default()
        };
        let boot_mat = Material {
            color: [
                (cfg.secondary[0] * 0.65).max(0.08),
                (cfg.secondary[1] * 0.65).max(0.08),
                (cfg.secondary[2] * 0.65).max(0.10),
            ],
            metallic: 0.3,
            roughness: 0.48,
            ..Default::default()
        };

        let torso_w = if is_mech { 0.62 } else if is_chibi { 0.46 } else { 0.48 } * s;
        let torso_h = if is_chibi { 0.46 } else { 0.56 } * s;
        let torso_d = if is_mech { 0.36 } else { 0.28 } * s;

        // 1. TORSO (pivot at hip y = 0.0)
        let mut torso = GeomMesh::make_rounded_box(torso_w, torso_h, torso_d, 0.07 * s, 2);
        torso.translate(0.0, torso_h * 0.5 + 0.02 * s, 0.0);
        torso.apply_material(primary_mat);

        // Chest armor plate + glowing core emblem
        let mut chest_plate =
            GeomMesh::make_rounded_box(torso_w * 0.86, torso_h * 0.52, torso_d * 0.42, 0.04 * s, 2);
        chest_plate.translate(0.0, torso_h * 0.64, -torso_d * 0.40);
        chest_plate.apply_material(if is_tactical { dark_gear_mat } else { secondary_mat });
        torso.merge_with(&chest_plate, "add");

        let mut emblem = GeomMesh::make_rounded_box(0.12 * s, 0.09 * s, 0.05 * s, 0.015 * s, 1);
        emblem.translate(0.0, torso_h * 0.68, -torso_d * 0.60);
        emblem.apply_material(accent_glow_mat);
        torso.merge_with(&emblem, "add");

        // Waist belt / pelvis
        let mut belt = GeomMesh::make_rounded_box(torso_w * 0.96, 0.14 * s, torso_d * 1.02, 0.03 * s, 1);
        belt.translate(0.0, 0.05 * s, 0.0);
        belt.apply_material(dark_gear_mat);
        torso.merge_with(&belt, "add");

        // Shoulder pauldrons
        let sh_x = torso_w * 0.56;
        let sh_y = torso_h * 0.88;
        for sign in [-1.0f32, 1.0f32] {
            let mut pad = GeomMesh::make_sphere(if is_mech || is_knight { 0.15 * s } else { 0.115 * s }, 12);
            pad.scale(1.0, 0.82, 1.0);
            pad.translate(sign * sh_x, sh_y, 0.0);
            pad.apply_material(if is_knight { primary_mat } else { secondary_mat });
            torso.merge_with(&pad, "add");
        }

        // Back accessory attached directly to torso so it leans & breathes with the chest!
        match cfg.pack.to_ascii_lowercase().as_str() {
            "backpack" => {
                let mut bp = GeomMesh::make_rounded_box(0.32 * s, 0.40 * s, 0.18 * s, 0.05 * s, 2);
                bp.translate(0.0, torso_h * 0.58, torso_d * 0.68);
                bp.apply_material(secondary_mat);
                torso.merge_with(&bp, "add");
                let mut strip = GeomMesh::make_box(0.18 * s, 0.05 * s, 0.04 * s);
                strip.translate(0.0, torso_h * 0.72, torso_d * 0.78 + 0.07 * s);
                strip.apply_material(accent_glow_mat);
                torso.merge_with(&strip, "add");
            }
            "jetpack" => {
                for sign in [-1.0f32, 1.0f32] {
                    let mut pod = GeomMesh::make_capsule(0.085 * s, 0.36 * s, 10);
                    pod.translate(sign * 0.12 * s, torso_h * 0.60, torso_d * 0.68);
                    pod.apply_material(dark_gear_mat);
                    torso.merge_with(&pod, "add");
                    let mut nozzle = GeomMesh::make_cone(0.075 * s, 0.10 * s, 10);
                    nozzle.translate(sign * 0.12 * s, torso_h * 0.36, torso_d * 0.68);
                    nozzle.apply_material(accent_glow_mat);
                    torso.merge_with(&nozzle, "add");
                }
            }
            "cape" => {
                let mut cape = GeomMesh::make_rounded_box(torso_w * 0.92, 0.66 * s, 0.05 * s, 0.015 * s, 1);
                cape.rotate_deg(12.0, 0.0, 0.0);
                cape.translate(0.0, torso_h * 0.44, torso_d * 0.62);
                cape.apply_material(Material {
                    color: cfg.accent,
                    roughness: 0.78,
                    ..Default::default()
                });
                torso.merge_with(&cape, "add");
            }
            _ => {}
        }

        // 2. HEAD (pivot at neck)
        let head_r = if is_chibi { 0.24 } else if is_mech { 0.17 } else { 0.19 } * s;
        let head_pivot = [0.0, torso_h + 0.01 * s, 0.0];
        let mut head = if is_mech {
            let mut h = GeomMesh::make_rounded_box(head_r * 2.0, head_r * 1.65, head_r * 1.9, 0.05 * s, 2);
            h.translate(0.0, head_r * 0.95, 0.0);
            h
        } else {
            let mut h = GeomMesh::make_sphere(head_r, 16);
            h.scale(0.96, 1.04, 1.0);
            h.translate(0.0, head_r * 1.02, 0.0);
            h
        };
        head.apply_material(if is_tactical || is_knight {
            primary_mat
        } else {
            Material {
                color: [0.90, 0.93, 0.97],
                metallic: 0.25,
                roughness: 0.18,
                clearcoat: 1.0,
                ..Default::default()
            }
        });

        // Expressive glowing visor / goggles facing -Z
        let mut visor = GeomMesh::make_rounded_box(
            head_r * 1.48,
            head_r * 0.46,
            head_r * 0.56,
            0.03 * s,
            2,
        );
        visor.translate(0.0, head_r * 1.06, -head_r * 0.74);
        visor.apply_material(accent_glow_mat);
        head.merge_with(&visor, "add");

        // Helmet crest / crown detail for knight / cyber / tactical
        if is_knight {
            let mut crest = GeomMesh::make_rounded_box(0.06 * s, 0.18 * s, head_r * 1.7, 0.02 * s, 1);
            crest.translate(0.0, head_r * 2.0, 0.02 * s);
            crest.apply_material(accent_glow_mat);
            head.merge_with(&crest, "add");
        } else if is_tactical {
            let mut brim = GeomMesh::make_rounded_box(head_r * 1.7, 0.06 * s, head_r * 1.85, 0.02 * s, 1);
            brim.translate(0.0, head_r * 1.42, -0.03 * s);
            brim.apply_material(dark_gear_mat);
            head.merge_with(&brim, "add");
        }

        // 3. LEFT & RIGHT ARMS (pivot at shoulder)
        let arm_len = if is_chibi { 0.40 } else { 0.54 } * s;
        let arm_r = if is_mech { 0.095 } else { 0.075 } * s;
        let arm_y_pivot = torso_h * 0.84;
        let arm_x_pivot = torso_w * 0.62;

        let build_arm = |with_weapon: bool| -> GeomMesh {
            let mut upper = GeomMesh::make_capsule(arm_r, arm_len * 0.56, 12);
            upper.translate(0.0, -arm_len * 0.24, 0.0);
            upper.apply_material(primary_mat);

            let mut forearm = GeomMesh::make_capsule(arm_r * 0.90, arm_len * 0.54, 12);
            forearm.translate(0.0, -arm_len * 0.72, -0.02 * s);
            forearm.apply_material(secondary_mat);
            upper.merge_with(&forearm, "add");

            let mut hand = GeomMesh::make_sphere(arm_r * 0.96, 10);
            hand.translate(0.0, -arm_len * 0.96, -0.04 * s);
            hand.apply_material(dark_gear_mat);
            upper.merge_with(&hand, "add");

            if with_weapon {
                let hand_y = -arm_len * 0.92;
                match cfg.weapon.to_ascii_lowercase().as_str() {
                    "rifle" => {
                        let mut body = GeomMesh::make_rounded_box(0.08 * s, 0.13 * s, 0.68 * s, 0.015 * s, 1);
                        body.translate(0.0, hand_y, -0.26 * s);
                        body.apply_material(dark_gear_mat);
                        upper.merge_with(&body, "add");
                        let mut barrel = GeomMesh::make_cylinder(0.024 * s, 0.34 * s, 10);
                        barrel.rotate_deg(90.0, 0.0, 0.0);
                        barrel.translate(0.0, hand_y + 0.02 * s, -0.70 * s);
                        barrel.apply_material(Material {
                            color: [0.35, 0.38, 0.44],
                            metallic: 0.9,
                            roughness: 0.24,
                            ..Default::default()
                        });
                        upper.merge_with(&barrel, "add");
                        let mut sight = GeomMesh::make_box(0.04 * s, 0.04 * s, 0.14 * s);
                        sight.translate(0.0, hand_y + 0.09 * s, -0.22 * s);
                        sight.apply_material(accent_glow_mat);
                        upper.merge_with(&sight, "add");
                    }
                    "blaster" => {
                        let mut body = GeomMesh::make_rounded_box(0.09 * s, 0.13 * s, 0.42 * s, 0.02 * s, 1);
                        body.translate(0.0, hand_y + 0.02 * s, -0.20 * s);
                        body.apply_material(dark_gear_mat);
                        upper.merge_with(&body, "add");
                        let mut core = GeomMesh::make_box(0.05 * s, 0.045 * s, 0.26 * s);
                        core.translate(0.0, hand_y + 0.05 * s, -0.28 * s);
                        core.apply_material(accent_glow_mat);
                        upper.merge_with(&core, "add");
                    }
                    "sword" => {
                        let mut hilt = GeomMesh::make_cylinder(0.026 * s, 0.24 * s, 8);
                        hilt.rotate_deg(90.0, 0.0, 0.0);
                        hilt.translate(0.0, hand_y, -0.06 * s);
                        hilt.apply_material(dark_gear_mat);
                        upper.merge_with(&hilt, "add");
                        let mut guard = GeomMesh::make_box(0.24 * s, 0.05 * s, 0.05 * s);
                        guard.translate(0.0, hand_y, -0.18 * s);
                        guard.apply_material(accent_glow_mat);
                        upper.merge_with(&guard, "add");
                        let mut blade = GeomMesh::make_rounded_box(0.045 * s, 0.08 * s, 0.86 * s, 0.01 * s, 1);
                        blade.translate(0.0, hand_y, -0.62 * s);
                        blade.apply_material(Material {
                            color: [0.85, 0.92, 1.0],
                            metallic: 0.95,
                            roughness: 0.12,
                            clearcoat: 1.0,
                            emissive: 0.35,
                            ..Default::default()
                        });
                        upper.merge_with(&blade, "add");
                    }
                    "staff" => {
                        let mut shaft = GeomMesh::make_cylinder(0.028 * s, 1.35 * s, 10);
                        shaft.translate(0.0, hand_y + 0.28 * s, -0.10 * s);
                        shaft.apply_material(Material {
                            color: [0.46, 0.30, 0.18],
                            roughness: 0.6,
                            pattern: SurfacePattern::Wood,
                            ..Default::default()
                        });
                        upper.merge_with(&shaft, "add");
                        let mut orb = GeomMesh::make_sphere(0.12 * s, 12);
                        orb.translate(0.0, hand_y + 0.98 * s, -0.10 * s);
                        orb.apply_material(accent_glow_mat);
                        upper.merge_with(&orb, "add");
                    }
                    _ => {}
                }
            }
            upper
        };

        let left_arm = build_arm(false);
        let right_arm = build_arm(true);

        // 4. LEFT & RIGHT LEGS (pivot at hip y = 0.0, feet at y = -leg_len)
        let leg_len = if is_chibi { 0.42 } else { 0.66 } * s;
        let leg_r = if is_mech { 0.11 } else { 0.092 } * s;
        let hip_x = torso_w * 0.28;

        let build_leg = || -> GeomMesh {
            let mut thigh = GeomMesh::make_capsule(leg_r, leg_len * 0.56, 12);
            thigh.translate(0.0, -leg_len * 0.25, 0.0);
            thigh.apply_material(secondary_mat);

            let mut shin = GeomMesh::make_capsule(leg_r * 0.90, leg_len * 0.52, 12);
            shin.translate(0.0, -leg_len * 0.70, 0.01 * s);
            shin.apply_material(primary_mat);
            thigh.merge_with(&shin, "add");

            let mut boot = GeomMesh::make_rounded_box(leg_r * 2.05, 0.13 * s, leg_r * 3.1, 0.03 * s, 1);
            boot.translate(0.0, -leg_len + 0.065 * s, -0.05 * s);
            boot.apply_material(boot_mat);
            thigh.merge_with(&boot, "add");
            thigh
        };

        let left_leg = build_leg();
        let right_leg = build_leg();

        // Shift everything vertically so bounding box stays nicely centered around `y = 0.0`
        let center_y_shift = (leg_len - (torso_h + head_r * 2.0)) * 0.22;

        let limbs = vec![
            RigLimb {
                kind: LimbKind::Torso,
                pivot: [0.0, center_y_shift, 0.0],
                mesh: torso,
            },
            RigLimb {
                kind: LimbKind::Head,
                pivot: [head_pivot[0], head_pivot[1] + center_y_shift, head_pivot[2]],
                mesh: head,
            },
            RigLimb {
                kind: LimbKind::LeftArm,
                pivot: [-arm_x_pivot, arm_y_pivot + center_y_shift, 0.0],
                mesh: left_arm,
            },
            RigLimb {
                kind: LimbKind::RightArm,
                pivot: [arm_x_pivot, arm_y_pivot + center_y_shift, 0.0],
                mesh: right_arm,
            },
            RigLimb {
                kind: LimbKind::LeftLeg,
                pivot: [-hip_x, center_y_shift, 0.0],
                mesh: left_leg,
            },
            RigLimb {
                kind: LimbKind::RightLeg,
                pivot: [hip_x, center_y_shift, 0.0],
                mesh: right_leg,
            },
        ];

        Self {
            config: cfg.clone(),
            limbs,
        }
    }

    /// Merge all limbs in their bind pose into one watertight combined `GeomMesh`
    /// (used for physics AABB, collider fitting, GLB export, and Layer 1 geometry checks).
    pub fn to_combined_mesh(&self) -> GeomMesh {
        let mut combined: Option<GeomMesh> = None;
        for limb in &self.limbs {
            let mut m = limb.mesh.clone();
            m.translate(limb.pivot[0], limb.pivot[1], limb.pivot[2]);
            match &mut combined {
                None => combined = Some(m),
                Some(acc) => acc.merge_with(&m, "add"),
            }
        }
        combined.unwrap_or_else(|| GeomMesh::make_capsule(0.35, 1.65, 14))
    }
}

/// Evaluated procedural pose for a single limb (relative to character entity root).
#[derive(Debug, Clone, Copy)]
pub struct LimbPose {
    pub offset: [f32; 3],
    /// Local Euler XYZ rotation in degrees around the limb's pivot.
    pub rot_deg: [f32; 3],
}

/// Evaluated full-body procedural animation pose (deterministic, purely visual).
#[derive(Debug, Clone, Copy)]
pub struct RigPose {
    pub root_bob_y: f32,
    pub root_lean_x_deg: f32,
    pub root_squash_y: f32,
    pub torso: LimbPose,
    pub head: LimbPose,
    pub left_arm: LimbPose,
    pub right_arm: LimbPose,
    pub left_leg: LimbPose,
    pub right_leg: LimbPose,
}

impl RigPose {
    pub fn limb_pose(&self, kind: LimbKind) -> LimbPose {
        match kind {
            LimbKind::Torso => self.torso,
            LimbKind::Head => self.head,
            LimbKind::LeftArm => self.left_arm,
            LimbKind::RightArm => self.right_arm,
            LimbKind::LeftLeg => self.left_leg,
            LimbKind::RightLeg => self.right_leg,
        }
    }
}

/// Deterministically evaluate an articulated character's live procedural pose from velocity,
/// grounded state, elapsed time, weapon stance, and optional triggered action.
pub fn eval_rig_pose(
    vel: [f32; 3],
    is_grounded: bool,
    time_secs: f32,
    has_weapon: bool,
    action: Option<(&str, f32)>,
) -> RigPose {
    let horiz_speed = (vel[0] * vel[0] + vel[2] * vel[2]).sqrt();
    let run_blend = (horiz_speed / 4.2).clamp(0.0, 1.0);
    let stride_freq = 1.6 + horiz_speed * 0.28;
    let phase = time_secs * stride_freq * std::f32::consts::TAU;
    let swing = phase.sin();
    let breath = (time_secs * 2.4).sin();

    // Base idle / walk / run locomotion
    let leg_amp = 42.0 * run_blend;
    let arm_amp = 36.0 * run_blend;

    let mut root_bob_y = if is_grounded {
        breath * 0.015 * (1.0 - run_blend) + swing.abs() * 0.065 * run_blend
    } else {
        0.03
    };
    let mut root_lean_x_deg = -11.0 * run_blend;
    let mut root_squash_y = 1.0f32;

    let mut torso = LimbPose {
        offset: [0.0, breath * 0.012, 0.0],
        rot_deg: [0.0, swing * 7.0 * run_blend, 0.0],
    };
    let mut head = LimbPose {
        offset: [0.0, breath * 0.015, 0.0],
        rot_deg: [
            -root_lean_x_deg * 0.45,
            (time_secs * 1.1).sin() * 6.0 * (1.0 - run_blend),
            0.0,
        ],
    };
    let mut left_arm = LimbPose {
        offset: [0.0, 0.0, 0.0],
        rot_deg: [-swing * arm_amp, 0.0, -5.0 - breath * 2.0],
    };
    let mut right_arm = LimbPose {
        offset: [0.0, 0.0, 0.0],
        rot_deg: if has_weapon {
            // Ready-aim weapon posture
            [52.0 + swing * arm_amp * 0.22, -6.0, 4.0]
        } else {
            [swing * arm_amp, 0.0, 5.0 + breath * 2.0]
        },
    };
    let mut left_leg = LimbPose {
        offset: [0.0, 0.0, 0.0],
        rot_deg: [swing * leg_amp, 0.0, 0.0],
    };
    let mut right_leg = LimbPose {
        offset: [0.0, 0.0, 0.0],
        rot_deg: [-swing * leg_amp, 0.0, 0.0],
    };

    // Airborne jump/fall pose
    if !is_grounded {
        let vy_clamped = vel[1].clamp(-8.0, 8.0) / 8.0;
        left_leg.rot_deg[0] = 24.0 + vy_clamped * 12.0;
        right_leg.rot_deg[0] = -18.0 + vy_clamped * 10.0;
        left_arm.rot_deg[0] = 35.0;
        left_arm.rot_deg[2] = -24.0;
        if !has_weapon {
            right_arm.rot_deg[0] = 35.0;
            right_arm.rot_deg[2] = 24.0;
        }
        root_squash_y = 1.0 + vy_clamped.abs() * 0.06;
    }

    // Triggered action overlays (`play_anim(ent, kind)`)
    if let Some((act, age)) = action {
        match act {
            "shoot" | "attack" | "fire" => {
                let t = (age / 0.28).clamp(0.0, 1.0);
                let kick = (1.0 - t) * (1.0 - t);
                right_arm.rot_deg[0] = 82.0 + kick * 26.0;
                right_arm.offset[2] = kick * 0.09;
                torso.rot_deg[0] += kick * 8.0;
            }
            "slash" | "swing" => {
                let t = (age / 0.36).clamp(0.0, 1.0);
                let sweep = -110.0 + t * 175.0;
                right_arm.rot_deg[0] = 85.0 - sweep * 0.45;
                right_arm.rot_deg[1] = -35.0 + t * 75.0;
                torso.rot_deg[1] = -24.0 + t * 48.0;
            }
            "hurt" | "hit" => {
                let t = (age / 0.28).clamp(0.0, 1.0);
                let flinch = (1.0 - t).sin();
                root_lean_x_deg += flinch * 22.0;
                left_arm.rot_deg[2] -= flinch * 38.0;
                right_arm.rot_deg[2] += flinch * 38.0;
                root_squash_y = 1.0 - flinch * 0.12;
            }
            "celebrate" | "wave" | "win" => {
                let t = (age / 0.85).clamp(0.0, 1.0);
                let bounce = (t * std::f32::consts::TAU * 2.0).sin().abs();
                root_bob_y += bounce * 0.20;
                left_arm.rot_deg = [148.0, 0.0, -20.0 - bounce * 18.0];
                right_arm.rot_deg = [148.0, 0.0, 20.0 + bounce * 18.0];
                head.rot_deg[0] = 10.0;
            }
            _ => {}
        }
    }

    RigPose {
        root_bob_y,
        root_lean_x_deg,
        root_squash_y,
        torso,
        head,
        left_arm,
        right_arm,
        left_leg,
        right_leg,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn articulated_character_rigs_build_watertight_and_animate() {
        for style in ["adventurer", "tactical", "cyber", "knight", "mech", "stylized_2d"] {
            let cfg = CharacterRigConfig::from_style(style);
            let rig = CharacterRig::build(&cfg);
            assert_eq!(rig.limbs.len(), 6, "expected 6 articulated limbs for {}", style);
            for limb in &rig.limbs {
                assert!(
                    limb.mesh.is_watertight(),
                    "limb {:?} in style '{}' must be watertight",
                    limb.kind,
                    style
                );
            }
            let combined = rig.to_combined_mesh();
            assert!(combined.triangles.len() > 200);
            assert!(combined.is_watertight());
        }

        let idle = eval_rig_pose([0.0, 0.0, 0.0], true, 0.25, true, None);
        let peak_run_leg = (0..20)
            .map(|i| {
                eval_rig_pose([0.0, 0.0, -6.0], true, i as f32 * 0.025, true, None)
                    .left_leg
                    .rot_deg[0]
                    .abs()
            })
            .fold(0.0f32, f32::max);
        assert!(
            peak_run_leg > idle.left_leg.rot_deg[0].abs() + 25.0,
            "expected strong leg swing when running, got {}",
            peak_run_leg
        );

        let shoot = eval_rig_pose([0.0, 0.0, 0.0], true, 0.1, true, Some(("shoot", 0.02)));
        assert!(shoot.right_arm.rot_deg[0] > 90.0);

        assert!(GeomMesh::make_capsule(0.3, 1.4, 16).is_watertight());
        assert!(GeomMesh::make_rounded_box(1.0, 1.2, 0.8, 0.15, 3).is_watertight());
    }
}
