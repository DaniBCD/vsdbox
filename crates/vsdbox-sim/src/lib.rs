use rapier3d::math::glamx::EulerRot;
use rapier3d::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;
use vsdbox_abi::{
    abi_codes, FuzzReport, InputFrame, ScenarioReport, SimFailure, TelemetryValue,
    Vec3 as AbiVec3, VerifyReport,
};
use vsdbox_dsl::ir::{
    BodyKind, CaptureConfig, ColliderKind, CompiledGame, ExpectKind, FuzzConfig, PlayerMode,
    PrefabConfig, ScenarioConfig, StateDefault, WheelJointConfig, WorldSpace,
};
use vsdbox_vm::{HostWorld, RayHit, SandboxVm, VmError};

/// Snapshot of a single live entity transform for headless rendering or desktop display.
#[derive(Debug, Clone)]
pub struct EntitySnapshot {
    pub entity_id: u32,
    pub prefab_id: Option<u32>,
    pub part_name: Option<String>,
    pub rig_name: Option<String>,
    pub position: [f32; 3],
    /// Quaternion in `[x, y, z, w]` order.
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    pub is_grounded: bool,
    pub active_anim: Option<(String, f32)>,
    /// Visual facing yaw in radians (character `-Z` forward rotated around `+Y`).
    pub facing_yaw: Option<f32>,
    pub is_trigger: bool,
    pub is_player: bool,
}

/// Purely visual floating 3D healthbar above an entity (never affects physics or `state_hash`).
#[derive(Debug, Clone)]
pub struct HealthbarSnapshot {
    pub entity_id: u32,
    pub position: [f32; 3],
    pub y_offset: f32,
    pub cur: f32,
    pub max: f32,
    pub color: [f32; 3],
}

/// Purely visual transient VFX burst (never affects physics or `state_hash`).
#[derive(Debug, Clone)]
pub struct VfxEvent {
    pub kind: String,
    pub position: [f32; 3],
    pub color: [f32; 3],
    pub scale: f32,
    pub age_secs: f32,
}

/// Purely visual camera shake request (never affects physics or `state_hash`).
#[derive(Debug, Clone, Copy)]
pub struct ShakeEvent {
    pub intensity: f32,
    pub duration: f32,
}

/// Purely visual floating combat/score text popup (never affects physics or `state_hash`).
#[derive(Debug, Clone)]
pub struct FloatingTextEvent {
    pub text: String,
    pub position: [f32; 3],
    pub color: [f32; 3],
    pub age_secs: f32,
}

/// Purely audio procedural SFX event (never affects physics or `state_hash`).
#[derive(Debug, Clone)]
pub struct SfxEvent {
    pub kind: String,
    pub pitch: f32,
    pub volume: f32,
}

/// Purely audio procedural background music track change (never affects physics or `state_hash`).
#[derive(Debug, Clone)]
pub struct MusicEvent {
    pub track: String,
    pub volume: f32,
}

/// Purely visual NPC/mission dialogue box overlay (never affects physics or `state_hash`).
#[derive(Debug, Clone)]
pub struct DialogueBanner {
    pub speaker: String,
    pub text: String,
    pub time_left: f32,
}

/// Purely visual top-center mission/notification toast (never affects physics or `state_hash`).
#[derive(Debug, Clone)]
pub struct ToastBanner {
    pub text: String,
    pub time_left: f32,
}

/// Purely visual motion trail breadcrumb history for an entity with `trail:` enabled.
#[derive(Debug, Clone)]
pub struct EntityTrail {
    pub color: [f32; 3],
    pub points: Vec<[f32; 3]>,
}

/// Complete immutable scene frame captured at a specific simulation tick.
#[derive(Debug, Clone)]
pub struct SceneSnapshot {
    pub tick: u32,
    pub sky: String,
    pub weather: String,
    pub entities: Vec<EntitySnapshot>,
    pub player_pose: Option<([f32; 3], [f32; 4])>,
    pub hud: BTreeMap<String, TelemetryValue>,
    pub vfx: Vec<VfxEvent>,
    pub floating_texts: Vec<FloatingTextEvent>,
    pub trails: Vec<EntityTrail>,
    pub healthbars: Vec<HealthbarSnapshot>,
    pub dialogue: Option<DialogueBanner>,
    pub toast: Option<ToastBanner>,
}

/// Deterministic xorshift64* PRNG (identical across all platforms).
#[derive(Debug, Clone)]
struct DetRng {
    state: u64,
}

impl DetRng {
    fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 { 0x9e3779b97f4a7c15 } else { seed },
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }

    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32)
    }
}

#[derive(Debug, Clone)]
struct WheelDriveState {
    torque: f32,
    steer_deg: f32,
}

#[derive(Debug, Clone)]
struct SimEntityMeta {
    body_handle: RigidBodyHandle,
    collider_handle: ColliderHandle,
    prefab_id: Option<u32>,
    part_name: Option<String>,
    rig_name: Option<String>,
    trail_color: Option<[f32; 3]>,
    is_trigger: bool,
    is_dynamic: bool,
    is_player: bool,
    destructible: bool,
    tags: HashSet<i32>,
}

/// Visual-only decorative entity (zero physics body/collider overhead, opaque rendering).
#[derive(Debug, Clone)]
struct DecorativeEntityMeta {
    prefab_id: u32,
    part_name: String,
    rig_name: Option<String>,
    trail_color: Option<[f32; 3]>,
    position: AbiVec3,
    rotation_deg: AbiVec3,
    tags: HashSet<i32>,
}

/// Deterministic Rapier3D physics host bridged to Wasmtime via `HostWorld`.
pub struct RapierHostWorld {
    game: CompiledGame,
    string_ids: HashMap<String, i32>,
    gravity: Vector,
    integration_parameters: IntegrationParameters,
    physics_pipeline: PhysicsPipeline,
    island_manager: IslandManager,
    broad_phase: DefaultBroadPhase,
    narrow_phase: NarrowPhase,
    rigid_body_set: RigidBodySet,
    collider_set: ColliderSet,
    impulse_joint_set: ImpulseJointSet,
    multibody_joint_set: MultibodyJointSet,
    soft_body_set: SoftBodySet,
    ccd_solver: CCDSolver,
    entities: BTreeMap<u32, SimEntityMeta>,
    decorative_entities: BTreeMap<u32, DecorativeEntityMeta>,
    group_entities: BTreeMap<u32, Vec<u32>>,
    collider_to_entity: HashMap<ColliderHandle, u32>,
    next_entity_id: u32,
    wheel_drives: HashMap<u32, WheelDriveState>,
    prev_kinematic_pos: BTreeMap<u32, Vector>,
    pending_despawns: Vec<u32>,
    current_sky: String,
    current_weather: String,
    active_vfx: Vec<VfxEvent>,
    pending_vfx: Vec<VfxEvent>,
    pending_shake: Option<ShakeEvent>,
    active_floating_texts: Vec<FloatingTextEvent>,
    pending_floating_texts: Vec<FloatingTextEvent>,
    pending_hitstop_ms: f32,
    pending_sfx: Vec<SfxEvent>,
    pending_music: Option<MusicEvent>,
    active_dialogue: Option<DialogueBanner>,
    active_toast: Option<ToastBanner>,
    entity_trails: BTreeMap<u32, ([f32; 3], Vec<[f32; 3]>)>,
    active_anims: HashMap<u32, (String, f32)>,
    healthbars: BTreeMap<u32, (f32, f32, [f32; 3])>,
    visual_facing: HashMap<u32, f32>,
    rng: DetRng,
}

fn to_rapier_vec(v: AbiVec3) -> Vector {
    Vector::new(v.x, v.y, v.z)
}

fn from_rapier_vec(v: Vector) -> AbiVec3 {
    AbiVec3::new(v.x, v.y, v.z)
}

impl RapierHostWorld {
    pub fn new(game: &CompiledGame, seed: u64) -> Self {
        let mut string_ids = HashMap::new();
        for (i, s) in game.strings.iter().enumerate() {
            string_ids.insert(s.clone(), i as i32);
        }

        let mut integration_parameters = IntegrationParameters::default();
        integration_parameters.dt = 1.0 / (game.world.tick_hz.max(1) as f32);

        let wheel_entity_ids: HashSet<u32> = game.joints.iter().map(|j| j.wheel_entity_id).collect();

        let mut host = Self {
            game: game.clone(),
            string_ids,
            gravity: to_rapier_vec(game.world.gravity),
            integration_parameters,
            physics_pipeline: PhysicsPipeline::new(),
            island_manager: IslandManager::new(),
            broad_phase: DefaultBroadPhase::new(),
            narrow_phase: NarrowPhase::new(),
            rigid_body_set: RigidBodySet::new(),
            collider_set: ColliderSet::new(),
            impulse_joint_set: ImpulseJointSet::new(),
            multibody_joint_set: MultibodyJointSet::new(),
            soft_body_set: SoftBodySet::new(),
            ccd_solver: CCDSolver::new(),
            entities: BTreeMap::new(),
            decorative_entities: BTreeMap::new(),
            group_entities: BTreeMap::new(),
            collider_to_entity: HashMap::new(),
            next_entity_id: 1,
            wheel_drives: HashMap::new(),
            prev_kinematic_pos: BTreeMap::new(),
            pending_despawns: Vec::new(),
            current_sky: game.world.sky.clone(),
            current_weather: game.world.weather.clone(),
            active_vfx: Vec::new(),
            pending_vfx: Vec::new(),
            pending_shake: None,
            active_floating_texts: Vec::new(),
            pending_floating_texts: Vec::new(),
            pending_hitstop_ms: 0.0,
            pending_sfx: Vec::new(),
            pending_music: None,
            active_dialogue: None,
            active_toast: None,
            entity_trails: BTreeMap::new(),
            active_anims: HashMap::new(),
            healthbars: BTreeMap::new(),
            visual_facing: HashMap::new(),
            rng: DetRng::new(seed),
        };

        let mut max_id = 0u32;
        for ent in &game.entities {
            max_id = max_id.max(ent.id);
            let is_wheel = wheel_entity_ids.contains(&ent.id);
            host.spawn_with_id(ent.id, ent.prefab_id, ent.position, ent.rotation_deg, is_wheel);
        }

        // Spawn FPS/TPS/2D player body if not vehicle mode
        if let Some(pl) = &game.player {
            max_id = max_id.max(pl.entity_id);
            if !matches!(pl.mode, PlayerMode::Vehicle { .. }) {
                let is_2d = game.world.space == WorldSpace::TwoD
                    || matches!(pl.mode, PlayerMode::Side2D | PlayerMode::TopDown2D);
                let is_topdown = matches!(pl.mode, PlayerMode::TopDown2D);
                let is_side2d = matches!(pl.mode, PlayerMode::Side2D);
                let half_h = ((pl.height - 2.0 * pl.radius) * 0.5).max(0.1);
                let mut rb_builder = RigidBodyBuilder::dynamic()
                    .translation(to_rapier_vec(pl.spawn))
                    .linear_damping(if is_topdown { 4.0 } else { 0.5 })
                    .ccd_enabled(true);
                if is_2d {
                    rb_builder = rb_builder
                        .locked_axes(LockedAxes::TRANSLATION_LOCKED_Z | LockedAxes::ROTATION_LOCKED);
                } else {
                    rb_builder = rb_builder.lock_rotations();
                }
                if is_topdown {
                    rb_builder = rb_builder.gravity_scale(0.0);
                }
                let bh = host.rigid_body_set.insert(rb_builder.build());
                let col = if is_topdown {
                    ColliderBuilder::ball(pl.radius)
                        .friction(0.05)
                        .restitution(0.0)
                        .active_events(ActiveEvents::COLLISION_EVENTS)
                        .build()
                } else {
                    ColliderBuilder::capsule_y(half_h, pl.radius)
                        .friction(if is_side2d { 0.05 } else { 0.4 })
                        .restitution(0.0)
                        .active_events(ActiveEvents::COLLISION_EVENTS)
                        .build()
                };
                let ch = host.collider_set.insert_with_parent(col, bh, &mut host.rigid_body_set);
                host.collider_to_entity.insert(ch, pl.entity_id);
                host.entities.insert(
                    pl.entity_id,
                    SimEntityMeta {
                        body_handle: bh,
                        collider_handle: ch,
                        prefab_id: None,
                        part_name: pl.mesh_part.clone(),
                        rig_name: pl.rig_name.clone(),
                        trail_color: None,
                        is_trigger: false,
                        is_dynamic: true,
                        is_player: true,
                        destructible: false,
                        tags: HashSet::new(),
                    },
                );
            }
        }

        host.next_entity_id = max_id + 1;

        for j in &game.joints {
            host.wheel_drives.insert(
                j.id,
                WheelDriveState {
                    torque: 0.0,
                    steer_deg: 0.0,
                },
            );
        }

        host
    }

    fn snapshot_entities(&self) -> (Vec<EntitySnapshot>, Option<([f32; 3], [f32; 4])>) {
        let mut list = Vec::with_capacity(self.entities.len() + self.decorative_entities.len());
        let mut player_pose = None;
        let player_eid = self.game.player.as_ref().map(|p| p.entity_id);
        for (&eid, meta) in &self.entities {
            if let Some(rb) = self.rigid_body_set.get(meta.body_handle) {
                let pose = rb.position();
                let pos = [pose.translation.x, pose.translation.y, pose.translation.z];
                let rot = [
                    pose.rotation.x,
                    pose.rotation.y,
                    pose.rotation.z,
                    pose.rotation.w,
                ];
                let lv = rb.linvel();
                let vel = [lv.x, lv.y, lv.z];
                let is_grounded = lv.y.abs() < 0.45;
                if player_eid == Some(eid) {
                    player_pose = Some((pos, rot));
                }
                list.push(EntitySnapshot {
                    entity_id: eid,
                    prefab_id: meta.prefab_id,
                    part_name: meta.part_name.clone(),
                    rig_name: meta.rig_name.clone(),
                    position: pos,
                    rotation: rot,
                    velocity: vel,
                    is_grounded,
                    active_anim: self.active_anims.get(&eid).cloned(),
                    facing_yaw: self.visual_facing.get(&eid).copied(),
                    is_trigger: meta.is_trigger,
                    is_player: meta.is_player,
                });
            }
        }
        for (&eid, dec) in &self.decorative_entities {
            let rot = Rotation::from_euler(
                EulerRot::XYZ,
                dec.rotation_deg.x.to_radians(),
                dec.rotation_deg.y.to_radians(),
                dec.rotation_deg.z.to_radians(),
            );
            list.push(EntitySnapshot {
                entity_id: eid,
                prefab_id: Some(dec.prefab_id),
                part_name: Some(dec.part_name.clone()),
                rig_name: dec.rig_name.clone(),
                position: dec.position.to_array(),
                rotation: [rot.x, rot.y, rot.z, rot.w],
                velocity: [0.0, 0.0, 0.0],
                is_grounded: true,
                active_anim: self.active_anims.get(&eid).cloned(),
                facing_yaw: self.visual_facing.get(&eid).copied(),
                is_trigger: false,
                is_player: false,
            });
        }
        (list, player_pose)
    }

    fn snapshot_trails(&self) -> Vec<EntityTrail> {
        self.entity_trails
            .values()
            .filter(|(_, pts)| pts.len() >= 2)
            .map(|(col, pts)| EntityTrail {
                color: *col,
                points: pts.clone(),
            })
            .collect()
    }

    fn snapshot_healthbars(&self) -> Vec<HealthbarSnapshot> {
        let mut out = Vec::with_capacity(self.healthbars.len());
        for (&eid, &(cur, max, color)) in &self.healthbars {
            if max <= 0.0 {
                continue;
            }
            let (pos, part_name) = if let Some(meta) = self.entities.get(&eid) {
                let Some(rb) = self.rigid_body_set.get(meta.body_handle) else {
                    continue;
                };
                let t = rb.translation();
                ([t.x, t.y, t.z], meta.part_name.as_deref())
            } else if let Some(dec) = self.decorative_entities.get(&eid) {
                (dec.position.to_array(), Some(dec.part_name.as_str()))
            } else {
                continue;
            };
            let y_offset = part_name
                .and_then(|pn| self.game.part_aabbs.get(pn))
                .map(|bb| bb.max[1].max(0.8) + 0.42)
                .unwrap_or(1.35);
            out.push(HealthbarSnapshot {
                entity_id: eid,
                position: pos,
                y_offset,
                cur,
                max,
                color,
            });
        }
        out
    }

    fn spawn_with_id(
        &mut self,
        eid: u32,
        prefab_id: u32,
        pos: AbiVec3,
        rot_deg: AbiVec3,
        is_wheel: bool,
    ) {
        let Some(prefab) = self.game.prefabs.iter().find(|p| p.id == prefab_id).cloned() else {
            return;
        };
        let mut tags = HashSet::new();
        for t in &prefab.tags {
            if let Some(&sid) = self.string_ids.get(t) {
                tags.insert(sid);
            }
        }

        // Visual-only decorative entity: opaque mesh, zero Rapier body/collider overhead
        if matches!(prefab.body, BodyKind::Decorative) && !is_wheel {
            self.decorative_entities.insert(
                eid,
                DecorativeEntityMeta {
                    prefab_id,
                    part_name: prefab.part_name.clone(),
                    rig_name: prefab.rig_name.clone(),
                    trail_color: prefab.trail_color,
                    position: pos,
                    rotation_deg: rot_deg,
                    tags,
                },
            );
            return;
        }

        let Some(mesh) = self.game.parts.get(&prefab.part_name).cloned() else {
            return;
        };
        let bb = mesh.aabb();
        let he = bb.half_extents();

        let rot = Rotation::from_euler(
            EulerRot::XYZ,
            rot_deg.x.to_radians(),
            rot_deg.y.to_radians(),
            rot_deg.z.to_radians(),
        );
        let pose = Pose::from_parts(to_rapier_vec(pos), rot);

        let (mut rb_builder, is_dynamic) = if is_wheel {
            (RigidBodyBuilder::kinematic_position_based(), false)
        } else {
            match prefab.body {
                BodyKind::Static | BodyKind::Decorative => (RigidBodyBuilder::fixed(), false),
                BodyKind::Kinematic => (RigidBodyBuilder::kinematic_position_based(), false),
                BodyKind::Dynamic { mass } => {
                    let mut b = RigidBodyBuilder::dynamic()
                        .additional_mass(mass)
                        .linear_damping(prefab.linear_damping)
                        .angular_damping(prefab.angular_damping)
                        .ccd_enabled(true);
                    if self.game.world.space == WorldSpace::TwoD {
                        b = b.locked_axes(
                            LockedAxes::TRANSLATION_LOCKED_Z
                                | LockedAxes::ROTATION_LOCKED_X
                                | LockedAxes::ROTATION_LOCKED_Y,
                        );
                    } else if prefab.rig_name.is_some() {
                        // Keep dynamic humanoid/character rigs upright during locomotion
                        b = b.lock_rotations();
                    }
                    (b, true)
                }
            }
        };
        rb_builder = rb_builder.pose(pose);
        let bh = self.rigid_body_set.insert(rb_builder.build());

        let mut col_builder = build_collider(&prefab, &mesh, he);
        if is_wheel || prefab.trigger {
            col_builder = col_builder.sensor(true);
        } else {
            col_builder = col_builder
                .friction(prefab.friction)
                .restitution(prefab.restitution);
        }
        col_builder = col_builder.active_events(ActiveEvents::COLLISION_EVENTS);

        let ch = self.collider_set.insert_with_parent(col_builder.build(), bh, &mut self.rigid_body_set);
        self.collider_to_entity.insert(ch, eid);

        self.entities.insert(
            eid,
            SimEntityMeta {
                body_handle: bh,
                collider_handle: ch,
                prefab_id: Some(prefab_id),
                part_name: Some(prefab.part_name.clone()),
                rig_name: prefab.rig_name.clone(),
                trail_color: prefab.trail_color,
                is_trigger: prefab.trigger,
                is_dynamic,
                is_player: false,
                destructible: prefab.destructible,
                tags,
            },
        );
    }

    fn apply_player_controls(&mut self, frame: &InputFrame) {
        let Some(pl) = self.game.player.clone() else {
            return;
        };
        if matches!(pl.mode, PlayerMode::Vehicle { .. }) {
            return;
        }
        let Some(meta) = self.entities.get(&pl.entity_id).cloned() else {
            return;
        };

        match pl.mode {
            PlayerMode::Side2D => {
                let jump_dir = if self.gravity.y <= 0.0 { 1.0 } else { -1.0 };
                let (pos, cur_v) = match self.rigid_body_set.get(meta.body_handle) {
                    Some(rb) => (rb.translation(), rb.linvel()),
                    None => return,
                };
                let grounded = if frame.jump && cur_v.y * jump_dir <= 0.35 {
                    let qp = self.broad_phase.as_query_pipeline(
                        self.narrow_phase.query_dispatcher(),
                        &self.rigid_body_set,
                        &self.collider_set,
                        QueryFilter::default()
                            .exclude_sensors()
                            .exclude_collider(meta.collider_handle),
                    );
                    let max_d = pl.height * 0.5 + 0.16;
                    let down = Vector::new(0.0, -jump_dir, 0.0);
                    // Probe center and left/right foot edges for crisp platform-ledge jumps
                    let foot_dx = pl.radius * 0.7;
                    [0.0, -foot_dx, foot_dx].iter().any(|&dx| {
                        let ray = Ray::new(Vector::new(pos.x + dx, pos.y, pos.z), down);
                        qp.cast_ray(&ray, max_d, true).is_some()
                    })
                } else {
                    false
                };

                if let Some(rb) = self.rigid_body_set.get_mut(meta.body_handle) {
                    let vx = frame.move_x.clamp(-1.0, 1.0) * pl.speed;
                    let vy = if grounded { jump_dir * pl.jump } else { cur_v.y };
                    rb.set_linvel(Vector::new(vx, vy, 0.0), true);
                }
            }
            PlayerMode::TopDown2D => {
                if let Some(rb) = self.rigid_body_set.get_mut(meta.body_handle) {
                    let mut dx = frame.move_x.clamp(-1.0, 1.0);
                    let raw_y = if frame.move_y.abs() > 1e-4 {
                        frame.move_y
                    } else {
                        frame.move_z
                    };
                    let mut dy = raw_y.clamp(-1.0, 1.0);
                    let len = (dx * dx + dy * dy).sqrt();
                    if len > 1.0 {
                        dx /= len;
                        dy /= len;
                    }
                    rb.set_linvel(Vector::new(dx * pl.speed, dy * pl.speed, 0.0), true);
                }
            }
            PlayerMode::Fps | PlayerMode::Tps => {
                if let Some(rb) = self.rigid_body_set.get_mut(meta.body_handle) {
                    let cur_v = rb.linvel();
                    let raw_x = frame.move_x.clamp(-1.0, 1.0) * pl.speed;
                    let raw_z = -frame.move_z.clamp(-1.0, 1.0) * pl.speed;
                    let (vx, vz) = if frame.look_yaw != 0.0 {
                        let (s, c) = frame.look_yaw.sin_cos();
                        (raw_x * c + raw_z * s, -raw_x * s + raw_z * c)
                    } else {
                        (raw_x, raw_z)
                    };
                    let mut vy = cur_v.y;
                    if frame.jump && cur_v.y.abs() < 0.25 {
                        let jump_dir = if self.gravity.y <= 0.0 { 1.0 } else { -1.0 };
                        vy = jump_dir * pl.jump;
                    }
                    rb.set_linvel(Vector::new(vx, vy, vz), true);
                }
            }
            PlayerMode::Vehicle { .. } => {}
        }
    }

    /// Deterministic raycast-suspension & tire force solver for wheel joints.
    fn apply_vehicle_suspension(&mut self) {
        let joints: Vec<WheelJointConfig> = self.game.joints.clone();
        if joints.is_empty() {
            return;
        }

        let qp = self.broad_phase.as_query_pipeline(
            self.narrow_phase.query_dispatcher(),
            &self.rigid_body_set,
            &self.collider_set,
            QueryFilter::default().exclude_sensors(),
        );

        let mut chassis_forces: HashMap<RigidBodyHandle, (Vector, Vector)> = HashMap::new();
        let mut wheel_positions: Vec<(RigidBodyHandle, Pose)> = Vec::new();

        for j in &joints {
            let Some(chassis_meta) = self.entities.get(&j.chassis_entity_id) else {
                continue;
            };
            let Some(chassis_rb) = self.rigid_body_set.get(chassis_meta.body_handle) else {
                continue;
            };
            let chassis_pose = *chassis_rb.position();
            let chassis_vel = chassis_rb.linvel();
            let chassis_angvel = chassis_rb.angvel();

            let local_anchor = to_rapier_vec(j.anchor);
            let world_anchor = chassis_pose.transform_point(local_anchor);
            let down_dir = chassis_pose.rotation * Vector::new(0.0, -1.0, 0.0);
            let wheel_radius = 0.42f32;
            let max_ray = j.suspension_rest + wheel_radius;

            let ray = Ray::new(world_anchor, down_dir);
            let hit = qp.cast_ray_and_get_normal(&ray, max_ray, true);

            let (wheel_offset_y, force_add, torque_add) = if let Some((col_h, inter)) = hit {
                if col_h == chassis_meta.collider_handle {
                    (-j.suspension_rest, Vector::ZERO, Vector::ZERO)
                } else {
                    let toi = inter.time_of_impact;
                    let compression = (max_ray - toi).clamp(0.0, j.suspension_rest + 0.25);
                    let r_arm = world_anchor - chassis_rb.center_of_mass();
                    let point_vel = chassis_vel + chassis_angvel.cross(r_arm);
                    let vert_vel = point_vel.dot(-down_dir);

                    let spring_f = (j.stiffness * compression - j.damping * vert_vel).max(0.0);
                    let mut total_f = (-down_dir) * spring_f;

                    let drive = self
                        .wheel_drives
                        .get(&j.id)
                        .cloned()
                        .unwrap_or(WheelDriveState {
                            torque: 0.0,
                            steer_deg: 0.0,
                        });

                    let steer_rad = if j.steerable {
                        drive.steer_deg.to_radians()
                    } else {
                        0.0
                    };
                    let steer_rot = Rotation::from_axis_angle(Vector::Y, -steer_rad);
                    let wheel_fwd = chassis_pose.rotation * (steer_rot * Vector::new(0.0, 0.0, -1.0));
                    let wheel_right = chassis_pose.rotation * (steer_rot * Vector::new(1.0, 0.0, 0.0));

                    let n = inter.normal;
                    let slope_fwd = wheel_fwd - n * wheel_fwd.dot(n);
                    let slope_fwd = if slope_fwd.length_squared() > 1e-5 {
                        slope_fwd.normalize()
                    } else {
                        wheel_fwd
                    };

                    if j.driven {
                        let drive_force = (drive.torque / wheel_radius).clamp(-4500.0, 4500.0);
                        total_f += slope_fwd * drive_force;
                    }

                    let lat_speed = point_vel.dot(wheel_right);
                    let lat_force = (-lat_speed * 2200.0).clamp(-3500.0, 3500.0);
                    total_f += wheel_right * lat_force;

                    let applied_torque = r_arm.cross(total_f);
                    (-(toi - wheel_radius).max(0.0), total_f, applied_torque)
                }
            } else {
                (-j.suspension_rest, Vector::ZERO, Vector::ZERO)
            };

            let entry = chassis_forces
                .entry(chassis_meta.body_handle)
                .or_insert((Vector::ZERO, Vector::ZERO));
            entry.0 += force_add;
            entry.1 += torque_add;

            if let Some(wheel_meta) = self.entities.get(&j.wheel_entity_id) {
                let w_pos = chassis_pose.transform_point(Vector::new(
                    j.anchor.x,
                    j.anchor.y + wheel_offset_y,
                    j.anchor.z,
                ));
                wheel_positions.push((
                    wheel_meta.body_handle,
                    Pose::from_parts(w_pos, chassis_pose.rotation),
                ));
            }
        }

        for (bh, (f, t)) in chassis_forces {
            if let Some(rb) = self.rigid_body_set.get_mut(bh) {
                rb.reset_forces(true);
                rb.reset_torques(true);
                rb.add_force(f, true);
                rb.add_torque(t, true);
            }
        }
        for (wbh, pose) in wheel_positions {
            if let Some(rb) = self.rigid_body_set.get_mut(wbh) {
                rb.set_next_kinematic_position(pose);
            }
        }
    }

    fn despawn_now(&mut self, eid: u32) {
        self.decorative_entities.remove(&eid);
        self.entity_trails.remove(&eid);
        self.active_anims.remove(&eid);
        self.healthbars.remove(&eid);
        self.visual_facing.remove(&eid);
        self.prev_kinematic_pos.remove(&eid);
        if let Some(meta) = self.entities.remove(&eid) {
            self.collider_to_entity.remove(&meta.collider_handle);
            self.rigid_body_set.remove(
                meta.body_handle,
                &mut self.island_manager,
                &mut self.collider_set,
                &mut self.impulse_joint_set,
                &mut self.multibody_joint_set,
                &mut self.soft_body_set,
                true,
            );
        }
    }

    fn flush_despawns(&mut self) {
        let to_remove: Vec<u32> = self.pending_despawns.drain(..).collect();
        for eid in to_remove {
            self.despawn_now(eid);
        }
    }

    /// Advance physics by 1 fixed timestep and collect canonical collision & sensor trigger pairs.
    fn step_physics(&mut self) -> (Vec<(u32, u32, f32)>, Vec<(u32, u32)>) {
        let dt = self.integration_parameters.dt;
        for ev in &mut self.active_vfx {
            ev.age_secs += dt;
        }
        self.active_vfx.retain(|ev| ev.age_secs < 0.65);

        for ft in &mut self.active_floating_texts {
            ft.age_secs += dt;
        }
        self.active_floating_texts.retain(|ft| ft.age_secs < 1.15);

        if let Some(ref mut d) = self.active_dialogue {
            d.time_left -= dt;
            if d.time_left <= 0.0 {
                self.active_dialogue = None;
            }
        }
        if let Some(ref mut t) = self.active_toast {
            t.time_left -= dt;
            if t.time_left <= 0.0 {
                self.active_toast = None;
            }
        }

        for (_, age) in self.active_anims.values_mut() {
            *age += dt;
        }
        let (game, entities, decorative) = (&self.game, &self.entities, &self.decorative_entities);
        self.active_anims.retain(|eid, (name, age)| {
            // Skeletal clips last as long as authored; procedural rig actions 0.9 s.
            let part = entities
                .get(eid)
                .and_then(|m| m.part_name.as_ref())
                .or_else(|| decorative.get(eid).map(|d| &d.part_name));
            let clip_secs = part
                .and_then(|p| game.parts.get(p))
                .and_then(|m| m.skin.as_ref())
                .and_then(|s| s.find_clip(name).map(|i| s.clips[i].duration));
            *age < clip_secs.map_or(0.90, |d| d.max(0.90))
        });

        // Deterministic moving kinematic platform carry: carry dynamic riders standing on moved platforms
        let mut moved_platforms: Vec<(ColliderHandle, Vector)> = Vec::new();
        for (&eid, meta) in &self.entities {
            if meta.is_dynamic || meta.is_trigger {
                continue;
            }
            if let Some(rb) = self.rigid_body_set.get(meta.body_handle) {
                if rb.is_kinematic() {
                    let cur = rb.translation();
                    if let Some(&prev) = self.prev_kinematic_pos.get(&eid) {
                        let delta = cur - prev;
                        if delta.length_squared() > 1e-8 && delta.length_squared() < 16.0 {
                            moved_platforms.push((meta.collider_handle, delta));
                        }
                    }
                    self.prev_kinematic_pos.insert(eid, cur);
                }
            }
        }
        if !moved_platforms.is_empty() {
            let mut rider_shifts: Vec<(RigidBodyHandle, Vector)> = Vec::new();
            let down = Vector::new(0.0, -1.0, 0.0);
            for meta in self.entities.values() {
                if !meta.is_dynamic || meta.is_trigger {
                    continue;
                }
                let Some(rb) = self.rigid_body_set.get(meta.body_handle) else {
                    continue;
                };
                if rb.linvel().y > 0.6 {
                    continue;
                }
                let pos = rb.translation();
                let half_y = self
                    .collider_set
                    .get(meta.collider_handle)
                    .map(|c| {
                        let aabb = c.compute_aabb();
                        ((aabb.maxs.y - aabb.mins.y) * 0.5).max(0.2)
                    })
                    .unwrap_or(0.6);
                let ray = Ray::new(pos, down);
                for &(plat_ch, delta) in &moved_platforms {
                    let Some(pcol) = self.collider_set.get(plat_ch) else {
                        continue;
                    };
                    let max_d = half_y + 0.22 + delta.y.abs();
                    if pcol.shape().cast_ray(pcol.position(), &ray, max_d, true).is_some() {
                        rider_shifts.push((meta.body_handle, delta));
                        break;
                    }
                }
            }
            for (bh, delta) in rider_shifts {
                if let Some(rb) = self.rigid_body_set.get_mut(bh) {
                    let next = rb.translation() + delta;
                    rb.set_translation(next, true);
                }
            }
        }

        // Update purely visual facing yaw for rigged characters moving horizontally
        for (&eid, meta) in &self.entities {
            let skinned = meta
                .part_name
                .as_ref()
                .and_then(|p| self.game.parts.get(p))
                .is_some_and(|m| m.skin.is_some());
            if meta.rig_name.is_some() || skinned {
                if let Some(rb) = self.rigid_body_set.get(meta.body_handle) {
                    let v = rb.linvel();
                    let speed_sq = v.x * v.x + v.z * v.z;
                    if speed_sq > 0.09 {
                        let target_yaw = (-v.x).atan2(-v.z);
                        self.visual_facing.insert(eid, target_yaw);
                    }
                }
            }
        }

        // Record purely visual trail breadcrumbs for entities whose prefab defines `trail: "#rrggbb"`
        for (&eid, meta) in &self.entities {
            if let Some(col) = meta.trail_color {
                if let Some(rb) = self.rigid_body_set.get(meta.body_handle) {
                    let t = rb.translation();
                    let p = [t.x, t.y, t.z];
                    let entry = self
                        .entity_trails
                        .entry(eid)
                        .or_insert_with(|| (col, Vec::with_capacity(14)));
                    let push = match entry.1.last() {
                        None => true,
                        Some(last) => {
                            let dx = p[0] - last[0];
                            let dy = p[1] - last[1];
                            let dz = p[2] - last[2];
                            dx * dx + dy * dy + dz * dz >= 0.015
                        }
                    };
                    if push {
                        if entry.1.len() >= 14 {
                            entry.1.remove(0);
                        }
                        entry.1.push(p);
                    }
                }
            }
        }
        for (&eid, dec) in &self.decorative_entities {
            if let Some(col) = dec.trail_color {
                let p = dec.position.to_array();
                let entry = self
                    .entity_trails
                    .entry(eid)
                    .or_insert_with(|| (col, Vec::with_capacity(14)));
                let push = match entry.1.last() {
                    None => true,
                    Some(last) => {
                        let dx = p[0] - last[0];
                        let dy = p[1] - last[1];
                        let dz = p[2] - last[2];
                        dx * dx + dy * dy + dz * dz >= 0.015
                    }
                };
                if push {
                    if entry.1.len() >= 14 {
                        entry.1.remove(0);
                    }
                    entry.1.push(p);
                }
            }
        }

        self.apply_vehicle_suspension();

        let (coll_tx, coll_rx) = std::sync::mpsc::channel();
        let (force_tx, _force_rx) = std::sync::mpsc::channel();
        let (tear_tx, _tear_rx) = std::sync::mpsc::channel();
        let event_handler = ChannelEventCollector::new(coll_tx, force_tx, tear_tx);

        self.physics_pipeline.step(
            self.gravity,
            &self.integration_parameters,
            &mut self.island_manager,
            &mut self.broad_phase,
            &mut self.narrow_phase,
            &mut self.rigid_body_set,
            &mut self.collider_set,
            &mut self.impulse_joint_set,
            &mut self.multibody_joint_set,
            &mut self.soft_body_set,
            &mut self.ccd_solver,
            &(),
            &event_handler,
        );

        let mut collisions = Vec::new();
        while let Ok(ev) = coll_rx.try_recv() {
            if let CollisionEvent::Started(h1, h2, flags) = ev {
                if flags.contains(CollisionEventFlags::SENSOR) {
                    continue;
                }
                if let (Some(&e1), Some(&e2)) = (
                    self.collider_to_entity.get(&h1),
                    self.collider_to_entity.get(&h2),
                ) {
                    let (a, b) = if e1 < e2 { (e1, e2) } else { (e2, e1) };
                    let v1 = self.pos_or_vel_diff(a, b);
                    collisions.push((a, b, v1));
                }
            }
        }
        collisions.sort_by_key(|&(a, b, _)| (a, b));
        collisions.dedup_by_key(|c| (c.0, c.1));

        let mut triggers = Vec::new();
        for (&eid, meta) in &self.entities {
            if !meta.is_trigger {
                continue;
            }
            for (c1, c2, intersecting) in self.narrow_phase.intersection_pairs_with(meta.collider_handle) {
                if !intersecting {
                    continue;
                }
                let other_col = if c1 == meta.collider_handle { c2 } else { c1 };
                if let Some(&other_id) = self.collider_to_entity.get(&other_col) {
                    if other_id != eid {
                        triggers.push((eid, other_id));
                    }
                }
            }
        }
        triggers.sort();
        triggers.dedup();

        (collisions, triggers)
    }

    fn pos_or_vel_diff(&self, a: u32, b: u32) -> f32 {
        let v1 = HostWorld::vel(self, a);
        let v2 = HostWorld::vel(self, b);
        AbiVec3::new(v1.x - v2.x, v1.y - v2.y, v1.z - v2.z).len()
    }

    fn check_nan_transforms(&self) -> Option<u32> {
        for (&eid, meta) in &self.entities {
            if let Some(rb) = self.rigid_body_set.get(meta.body_handle) {
                let t = rb.translation();
                let v = rb.linvel();
                if !t.is_finite() || !v.is_finite() {
                    return Some(eid);
                }
            }
        }
        None
    }

    fn check_tunneled(&self, eid: u32, prev: AbiVec3, cur: AbiVec3) -> bool {
        let delta = Vector::new(cur.x - prev.x, cur.y - prev.y, cur.z - prev.z);
        let dist = delta.length();
        if dist < 1.5 {
            return false;
        }
        let Some(meta) = self.entities.get(&eid) else {
            return false;
        };
        let qp = self.broad_phase.as_query_pipeline(
            self.narrow_phase.query_dispatcher(),
            &self.rigid_body_set,
            &self.collider_set,
            QueryFilter::only_fixed().exclude_sensors(),
        );
        let dir = delta / dist;
        let ray = Ray::new(to_rapier_vec(prev), dir);
        if let Some((col_h, toi)) = qp.cast_ray(&ray, dist, false) {
            if col_h != meta.collider_handle && toi > 0.05 && toi < dist - 0.05 {
                return true;
            }
        }
        false
    }

    fn physics_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        for (&eid, meta) in &self.entities {
            if let Some(rb) = self.rigid_body_set.get(meta.body_handle) {
                let t = rb.translation();
                for val in [eid, t.x.to_bits(), t.y.to_bits(), t.z.to_bits()] {
                    for b in val.to_le_bytes() {
                        h ^= b as u64;
                        h = h.wrapping_mul(0x100000001b3);
                    }
                }
            }
        }
        h
    }
}

impl HostWorld for RapierHostWorld {
    fn pos(&self, entity_id: u32) -> AbiVec3 {
        if let Some(meta) = self.entities.get(&entity_id) {
            if let Some(rb) = self.rigid_body_set.get(meta.body_handle) {
                return from_rapier_vec(rb.translation());
            }
        }
        if let Some(dec) = self.decorative_entities.get(&entity_id) {
            return dec.position;
        }
        AbiVec3::ZERO
    }

    fn vel(&self, entity_id: u32) -> AbiVec3 {
        if let Some(meta) = self.entities.get(&entity_id) {
            if let Some(rb) = self.rigid_body_set.get(meta.body_handle) {
                return from_rapier_vec(rb.linvel());
            }
        }
        AbiVec3::ZERO
    }

    fn rot(&self, entity_id: u32) -> AbiVec3 {
        if let Some(meta) = self.entities.get(&entity_id) {
            if let Some(rb) = self.rigid_body_set.get(meta.body_handle) {
                let (rx, ry, rz) = rb.position().rotation.to_euler(EulerRot::XYZ);
                return AbiVec3::new(rx.to_degrees(), ry.to_degrees(), rz.to_degrees());
            }
        }
        if let Some(dec) = self.decorative_entities.get(&entity_id) {
            return dec.rotation_deg;
        }
        AbiVec3::ZERO
    }

    fn set_pos(&mut self, entity_id: u32, pos: AbiVec3) {
        if let Some(meta) = self.entities.get(&entity_id) {
            if let Some(rb) = self.rigid_body_set.get_mut(meta.body_handle) {
                let v = to_rapier_vec(pos);
                if rb.is_kinematic() {
                    let mut pose = *rb.position();
                    pose.translation = v;
                    rb.set_next_kinematic_position(pose);
                    rb.set_translation(v, true);
                } else {
                    rb.set_translation(v, true);
                }
            }
            return;
        }
        if let Some(dec) = self.decorative_entities.get_mut(&entity_id) {
            dec.position = pos;
        }
    }

    fn set_vel(&mut self, entity_id: u32, vel: AbiVec3) {
        if let Some(meta) = self.entities.get(&entity_id) {
            if let Some(rb) = self.rigid_body_set.get_mut(meta.body_handle) {
                rb.set_linvel(to_rapier_vec(vel), true);
            }
        }
    }

    fn set_rot(&mut self, entity_id: u32, rot_deg: AbiVec3) {
        if let Some(meta) = self.entities.get(&entity_id) {
            if let Some(rb) = self.rigid_body_set.get_mut(meta.body_handle) {
                let rot = Rotation::from_euler(
                    EulerRot::XYZ,
                    rot_deg.x.to_radians(),
                    rot_deg.y.to_radians(),
                    rot_deg.z.to_radians(),
                );
                if rb.is_kinematic() {
                    let mut pose = *rb.position();
                    pose.rotation = rot;
                    rb.set_next_kinematic_position(pose);
                    rb.set_rotation(rot, true);
                } else {
                    rb.set_rotation(rot, true);
                }
            }
            return;
        }
        if let Some(dec) = self.decorative_entities.get_mut(&entity_id) {
            dec.rotation_deg = rot_deg;
        }
    }

    fn apply_force(&mut self, entity_id: u32, force: AbiVec3) {
        if let Some(meta) = self.entities.get(&entity_id) {
            if let Some(rb) = self.rigid_body_set.get_mut(meta.body_handle) {
                rb.add_force(to_rapier_vec(force), true);
            }
        }
    }

    fn apply_impulse(&mut self, entity_id: u32, impulse: AbiVec3) {
        if let Some(meta) = self.entities.get(&entity_id) {
            if let Some(rb) = self.rigid_body_set.get_mut(meta.body_handle) {
                RigidBody::apply_impulse(rb, to_rapier_vec(impulse), true);
            }
        }
    }

    fn set_gravity(&mut self, g: AbiVec3) {
        self.gravity = to_rapier_vec(g);
        for meta in self.entities.values() {
            if meta.is_dynamic {
                if let Some(rb) = self.rigid_body_set.get_mut(meta.body_handle) {
                    rb.wake_up(true);
                }
            }
        }
    }

    fn set_wheel_drive(&mut self, joint_id: u32, torque: f32, steer_deg: f32) {
        self.wheel_drives.insert(
            joint_id,
            WheelDriveState {
                torque,
                steer_deg,
            },
        );
    }

    fn spawn(&mut self, prefab_id: u32, pos: AbiVec3, rot_deg: AbiVec3) -> u32 {
        if self.entities.len() + self.decorative_entities.len() >= 1024 {
            return 0;
        }
        let eid = self.next_entity_id;
        self.next_entity_id += 1;
        self.spawn_with_id(eid, prefab_id, pos, rot_deg, false);
        eid
    }

    fn despawn(&mut self, entity_id: u32) {
        self.pending_despawns.push(entity_id);
    }

    fn load_group(&mut self, group_id: u32) {
        // Unload any prior instance of this group first to keep load_group idempotent
        self.unload_group(group_id);
        let Some(group) = self.game.groups.iter().find(|g| g.id == group_id).cloned() else {
            return;
        };
        let mut spawned = Vec::with_capacity(group.entities.len());
        for ge in &group.entities {
            let eid = self.spawn(ge.prefab_id, ge.position, ge.rotation_deg);
            if eid != 0 {
                spawned.push(eid);
            }
        }
        self.group_entities.insert(group_id, spawned);
    }

    fn unload_group(&mut self, group_id: u32) {
        if group_id == 0 {
            let all: Vec<Vec<u32>> = self
                .group_entities
                .values()
                .cloned()
                .collect();
            self.group_entities.clear();
            for list in all {
                for eid in list {
                    self.despawn_now(eid);
                }
            }
        } else if let Some(list) = self.group_entities.remove(&group_id) {
            for eid in list {
                self.despawn_now(eid);
            }
        }
    }

    fn has_tag(&self, entity_id: u32, tag_str_id: i32) -> bool {
        if let Some(m) = self.entities.get(&entity_id) {
            return m.tags.contains(&tag_str_id);
        }
        self.decorative_entities
            .get(&entity_id)
            .map(|d| d.tags.contains(&tag_str_id))
            .unwrap_or(false)
    }

    fn rand_f32(&mut self) -> f32 {
        self.rng.next_f32()
    }

    fn raycast(&self, origin: AbiVec3, dir: AbiVec3, max_dist: f32) -> Option<RayHit> {
        if !max_dist.is_finite() || max_dist <= 0.0 {
            return None;
        }
        let d = to_rapier_vec(dir);
        let len_sq = d.length_squared();
        if !len_sq.is_finite() || len_sq <= 1e-10 {
            return None;
        }
        let unit_dir = d / len_sq.sqrt();
        let ray = Ray::new(to_rapier_vec(origin), unit_dir);
        let qp = self.broad_phase.as_query_pipeline(
            self.narrow_phase.query_dispatcher(),
            &self.rigid_body_set,
            &self.collider_set,
            QueryFilter::default().exclude_sensors(),
        );
        let (col_h, inter) = qp.cast_ray_and_get_normal(&ray, max_dist, true)?;
        let &entity_id = self.collider_to_entity.get(&col_h)?;
        let dist = inter.time_of_impact;
        let pt = ray.point_at(dist);
        Some(RayHit {
            entity_id,
            dist,
            point: from_rapier_vec(pt),
            normal: from_rapier_vec(inter.normal),
        })
    }

    fn explode(&mut self, center: AbiVec3, radius: f32, force: f32) -> i32 {
        if !radius.is_finite() || radius <= 0.0 {
            return 0;
        }
        let c = to_rapier_vec(center);
        let mut to_destroy: Vec<u32> = Vec::new();
        let mut impulses: Vec<(RigidBodyHandle, Vector)> = Vec::new();

        for (&eid, meta) in &self.entities {
            let Some(rb) = self.rigid_body_set.get(meta.body_handle) else {
                continue;
            };
            let pos = rb.translation();
            let dist = if let Some(col) = self.collider_set.get(meta.collider_handle) {
                col.shape().distance_to_point(col.position(), c, true)
            } else {
                (pos - c).length()
            };
            if !dist.is_finite() || dist > radius {
                continue;
            }
            if meta.destructible {
                to_destroy.push(eid);
            } else if meta.is_dynamic && force.is_finite() && force != 0.0 {
                let mut delta = pos - c;
                if self.game.world.space == WorldSpace::TwoD {
                    delta.z = 0.0;
                }
                let dlen = delta.length();
                let dir = if dlen > 1e-4 {
                    let mut v = delta / dlen;
                    // Add a subtle upward lift when gravity is active so grounded bodies react crisply
                    if self.gravity.y < -0.5 {
                        v.y = (v.y + 0.35).min(1.0);
                    }
                    if self.game.world.space == WorldSpace::TwoD {
                        v.z = 0.0;
                    }
                    let nlen = v.length();
                    if nlen > 1e-4 { v / nlen } else { Vector::Y }
                } else {
                    Vector::Y
                };
                let falloff = (1.0 - (dist / radius).clamp(0.0, 1.0)).max(0.15);
                impulses.push((meta.body_handle, dir * (force * falloff)));
            }
        }

        let destroyed = to_destroy.len() as i32;
        for eid in to_destroy {
            self.despawn_now(eid);
        }
        for (bh, imp) in impulses {
            if let Some(rb) = self.rigid_body_set.get_mut(bh) {
                RigidBody::apply_impulse(rb, imp, true);
            }
        }
        // Automatically emit cinematic explosion VFX + shockwave ring + camera shake + SFX + hitstop
        let sc = (radius * 0.65).clamp(0.6, 3.5);
        self.push_vfx("explosion", center, [1.0, 0.50, 0.14], sc);
        self.push_vfx("ring", center, [1.0, 0.78, 0.28], sc * 1.15);
        self.push_vfx("smoke", center, [0.42, 0.45, 0.50], sc * 0.9);
        self.camera_shake((radius * 0.14).clamp(0.14, 0.65), 0.28);
        self.push_sfx("explosion", 1.0, 0.92);
        if destroyed > 0 {
            self.hitstop(45.0);
        }
        destroyed
    }

    fn count_in_radius(&self, center: AbiVec3, radius: f32, tag_str_id: i32) -> i32 {
        if !radius.is_finite() || radius <= 0.0 {
            return 0;
        }
        let c = to_rapier_vec(center);
        let any_tag = tag_str_id == 0 || self.game.string_by_id(tag_str_id).is_empty();
        let mut count = 0i32;

        for meta in self.entities.values() {
            if !any_tag && !meta.tags.contains(&tag_str_id) {
                continue;
            }
            let dist = if let Some(col) = self.collider_set.get(meta.collider_handle) {
                col.shape().distance_to_point(col.position(), c, true)
            } else if let Some(rb) = self.rigid_body_set.get(meta.body_handle) {
                (rb.translation() - c).length()
            } else {
                continue;
            };
            if dist.is_finite() && dist <= radius {
                count += 1;
            }
        }

        for dec in self.decorative_entities.values() {
            if !any_tag && !dec.tags.contains(&tag_str_id) {
                continue;
            }
            let dist = (to_rapier_vec(dec.position) - c).length();
            if dist.is_finite() && dist <= radius {
                count += 1;
            }
        }

        count
    }

    fn find_in_radius(&self, center: AbiVec3, radius: f32, tag_str_id: i32) -> u32 {
        if !radius.is_finite() || radius <= 0.0 {
            return 0;
        }
        let c = to_rapier_vec(center);
        let any_tag = tag_str_id == 0 || self.game.string_by_id(tag_str_id).is_empty();
        let mut best: Option<(f32, u32)> = None;

        for (&eid, meta) in &self.entities {
            if !any_tag && !meta.tags.contains(&tag_str_id) {
                continue;
            }
            let dist = if let Some(col) = self.collider_set.get(meta.collider_handle) {
                col.shape().distance_to_point(col.position(), c, true)
            } else if let Some(rb) = self.rigid_body_set.get(meta.body_handle) {
                (rb.translation() - c).length()
            } else {
                continue;
            };
            if dist.is_finite() && dist <= radius {
                let better = match best {
                    None => true,
                    Some((bd, beid)) => dist < bd || (dist == bd && eid < beid),
                };
                if better {
                    best = Some((dist, eid));
                }
            }
        }

        for (&eid, dec) in &self.decorative_entities {
            if !any_tag && !dec.tags.contains(&tag_str_id) {
                continue;
            }
            let dist = (to_rapier_vec(dec.position) - c).length();
            if dist.is_finite() && dist <= radius {
                let better = match best {
                    None => true,
                    Some((bd, beid)) => dist < bd || (dist == bd && eid < beid),
                };
                if better {
                    best = Some((dist, eid));
                }
            }
        }

        best.map(|(_, eid)| eid).unwrap_or(0)
    }

    fn vfx(&mut self, kind_str_id: i32, pos: AbiVec3, color_str_id: i32, scale: f32) {
        let kind = self.game.string_by_id(kind_str_id).to_string();
        let color_str = if color_str_id > 0 {
            self.game.string_by_id(color_str_id)
        } else {
            ""
        };
        let color = parse_vfx_color(color_str).unwrap_or_else(|| default_vfx_color(&kind));
        let sc = if scale.is_finite() {
            scale.clamp(0.1, 8.0)
        } else {
            1.0
        };
        self.push_vfx(&kind, pos, color, sc);
    }

    fn camera_shake(&mut self, intensity: f32, duration: f32) {
        if !intensity.is_finite() || !duration.is_finite() || intensity <= 0.0 || duration <= 0.0 {
            return;
        }
        let intensity = intensity.clamp(0.01, 3.0);
        let duration = duration.clamp(0.05, 2.5);
        match &mut self.pending_shake {
            Some(prev) => {
                prev.intensity = prev.intensity.max(intensity);
                prev.duration = prev.duration.max(duration);
            }
            None => {
                self.pending_shake = Some(ShakeEvent { intensity, duration });
            }
        }
    }

    fn floating_text(&mut self, text_str_id: i32, pos: AbiVec3, color_str_id: i32) {
        let text = self.game.string_by_id(text_str_id).to_string();
        if text.is_empty() {
            return;
        }
        let color_str = if color_str_id > 0 {
            self.game.string_by_id(color_str_id)
        } else {
            ""
        };
        let color = parse_vfx_color(color_str).unwrap_or([1.0, 0.92, 0.38]);
        let ev = FloatingTextEvent {
            text,
            position: pos.to_array(),
            color,
            age_secs: 0.0,
        };
        if self.active_floating_texts.len() >= 32 {
            self.active_floating_texts.remove(0);
        }
        self.active_floating_texts.push(ev.clone());
        if self.pending_floating_texts.len() < 32 {
            self.pending_floating_texts.push(ev);
        }
    }

    fn hitstop(&mut self, ms: f32) {
        if !ms.is_finite() || ms <= 0.0 {
            return;
        }
        let clamped = ms.clamp(10.0, 250.0);
        self.pending_hitstop_ms = self.pending_hitstop_ms.max(clamped);
    }

    fn sfx(&mut self, kind_str_id: i32, pitch: f32, volume: f32) {
        let kind = self.game.string_by_id(kind_str_id).to_string();
        if kind.is_empty() {
            return;
        }
        let p = if pitch.is_finite() {
            pitch.clamp(0.35, 3.0)
        } else {
            1.0
        };
        let v = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.85
        };
        self.push_sfx(&kind, p, v);
    }

    fn play_anim(&mut self, entity_id: u32, anim_str_id: i32) {
        let anim = self.game.string_by_id(anim_str_id).to_string();
        if anim.is_empty() {
            return;
        }
        self.active_anims.insert(entity_id, (anim, 0.0));
    }

    fn set_healthbar(&mut self, entity_id: u32, cur: f32, max: f32, color_str_id: i32) {
        if !cur.is_finite() || !max.is_finite() || max <= 0.0 {
            self.healthbars.remove(&entity_id);
            return;
        }
        let color_str = self.game.string_by_id(color_str_id);
        let ratio = (cur / max).clamp(0.0, 1.0);
        let rgb = if color_str.is_empty() {
            if ratio > 0.5 {
                [0.24, 0.90, 0.42]
            } else if ratio > 0.25 {
                [0.98, 0.78, 0.20]
            } else {
                [0.96, 0.25, 0.28]
            }
        } else {
            vsdbox_geom::parse_hex_color(color_str).unwrap_or([0.24, 0.90, 0.42])
        };
        self.healthbars.insert(entity_id, (cur.max(0.0), max, rgb));
    }

    fn has_los(&self, from: AbiVec3, to: AbiVec3) -> bool {
        let a = to_rapier_vec(from);
        let b = to_rapier_vec(to);
        let delta = b - a;
        let dist = delta.length();
        if !dist.is_finite() || dist <= 0.05 {
            return true;
        }
        let dir = delta / dist;
        let ray = Ray::new(a, dir);
        for meta in self.entities.values() {
            if meta.is_trigger {
                continue;
            }
            let Some(col) = self.collider_set.get(meta.collider_handle) else {
                continue;
            };
            if col.is_sensor() {
                continue;
            }
            let pos = col.position();
            if col.shape().contains_point(pos, a) || col.shape().contains_point(pos, b) {
                continue;
            }
            if col.shape().cast_ray(pos, &ray, dist, true).is_some() {
                return false;
            }
        }
        true
    }

    fn move_towards(&mut self, entity_id: u32, target: AbiVec3, speed: f32) {
        if !speed.is_finite() || speed <= 0.0 {
            return;
        }
        self.steer_entity_towards(entity_id, target, speed, 0.0);
    }

    fn steer_avoid(&mut self, entity_id: u32, target: AbiVec3, speed: f32, avoid_dist: f32) {
        if !speed.is_finite() || speed <= 0.0 {
            return;
        }
        let lookahead = if avoid_dist.is_finite() {
            avoid_dist.clamp(0.4, 20.0)
        } else {
            2.2
        };
        self.steer_entity_towards(entity_id, target, speed, lookahead);
    }

    fn set_sky(&mut self, sky_str_id: i32) {
        let s = self.game.string_by_id(sky_str_id).to_ascii_lowercase();
        if matches!(s.as_str(), "day" | "sunset" | "night" | "studio" | "flat") {
            self.current_sky = s;
        }
    }

    fn set_weather(&mut self, weather_str_id: i32) {
        let w = self.game.string_by_id(weather_str_id).to_ascii_lowercase();
        if matches!(w.as_str(), "auto" | "none" | "rain" | "snow" | "fireflies" | "ash") {
            self.current_weather = w;
        }
    }

    fn music(&mut self, track_str_id: i32, volume: f32) {
        let track = self.game.string_by_id(track_str_id).to_ascii_lowercase();
        if track.is_empty() {
            return;
        }
        let vol = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.45
        };
        self.pending_music = Some(MusicEvent { track, volume: vol });
    }

    fn dialogue(&mut self, speaker_str_id: i32, text_str_id: i32, duration: f32) {
        let speaker = self.game.string_by_id(speaker_str_id).to_string();
        let text = self.game.string_by_id(text_str_id).to_string();
        if text.is_empty() {
            self.active_dialogue = None;
            return;
        }
        let dur = if duration.is_finite() {
            duration.clamp(0.4, 20.0)
        } else {
            3.5
        };
        self.active_dialogue = Some(DialogueBanner {
            speaker,
            text,
            time_left: dur,
        });
    }

    fn toast(&mut self, text_str_id: i32, duration: f32) {
        let text = self.game.string_by_id(text_str_id).to_string();
        if text.is_empty() {
            self.active_toast = None;
            return;
        }
        let dur = if duration.is_finite() {
            duration.clamp(0.4, 15.0)
        } else {
            2.5
        };
        self.active_toast = Some(ToastBanner {
            text,
            time_left: dur,
        });
    }
}

impl RapierHostWorld {
    /// Shared deterministic steering helper for `move_towards` (`avoid_dist == 0`)
    /// and `steer_avoid` (`avoid_dist > 0`, casts 3 obstacle-avoidance feeler rays).
    fn steer_entity_towards(
        &mut self,
        entity_id: u32,
        target: AbiVec3,
        speed: f32,
        avoid_dist: f32,
    ) {
        let dt = self.integration_parameters.dt;
        let is_2d = self.game.world.space == WorldSpace::TwoD;

        if let Some(meta) = self.entities.get(&entity_id).cloned() {
            let Some(rb) = self.rigid_body_set.get(meta.body_handle) else {
                return;
            };
            let pos = rb.translation();
            let cur_vel = rb.linvel();
            let mut dx = target.x - pos.x;
            let mut dy = if is_2d {
                target.y - pos.y
            } else if self.gravity.y.abs() > 0.5 && meta.is_dynamic {
                0.0
            } else {
                target.y - pos.y
            };
            let mut dz = if is_2d { 0.0 } else { target.z - pos.z };

            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            if !dist.is_finite() || dist < 0.08 {
                if let Some(rb_mut) = self.rigid_body_set.get_mut(meta.body_handle) {
                    if meta.is_dynamic {
                        let vy = if self.gravity.y.abs() > 0.5 && !is_2d {
                            cur_vel.y
                        } else {
                            0.0
                        };
                        rb_mut.set_linvel(Vector::new(0.0, vy, 0.0), true);
                    }
                }
                return;
            }
            dx /= dist;
            dy /= dist;
            dz /= dist;

            // Deterministic 3-feeler obstacle avoidance in XZ (3D) or XY (2D)
            if avoid_dist > 0.05 && dist > 0.35 {
                let feeler_len = avoid_dist.min(dist);
                let qp = self.broad_phase.as_query_pipeline(
                    self.narrow_phase.query_dispatcher(),
                    &self.rigid_body_set,
                    &self.collider_set,
                    QueryFilter::default()
                        .exclude_sensors()
                        .exclude_collider(meta.collider_handle),
                );
                let cast_feeler = |origin: Vector, dir: Vector| -> f32 {
                    let ray = Ray::new(origin, dir);
                    qp.cast_ray(&ray, feeler_len, true)
                        .map(|(_, toi)| toi)
                        .unwrap_or(feeler_len)
                };

                if is_2d {
                    let check_2d = |ux: f32, uy: f32| -> f32 {
                        let d = Vector::new(ux, uy, 0.0);
                        let perp = Vector::new(-uy, ux, 0.0) * 0.35;
                        cast_feeler(pos, d)
                            .min(cast_feeler(pos + perp, d))
                            .min(cast_feeler(pos - perp, d))
                    };
                    let d_center = check_2d(dx, dy);
                    if d_center < feeler_len * 0.92 {
                        let mut best = (dx, dy);
                        let mut best_score = d_center;
                        for deg in [35.0f32, -35.0, 70.0, -70.0] {
                            let (sa, ca) = deg.to_radians().sin_cos();
                            let cx = dx * ca - dy * sa;
                            let cy = dx * sa + dy * ca;
                            let score = check_2d(cx, cy) - (deg.abs() / 180.0) * 0.20;
                            if score > best_score {
                                best_score = score;
                                best = (cx, cy);
                            }
                        }
                        dx = best.0;
                        dy = best.1;
                    }
                } else {
                    let horiz_len = (dx * dx + dz * dz).sqrt();
                    if horiz_len > 1e-4 {
                        let hx = dx / horiz_len;
                        let hz = dz / horiz_len;
                        let check_3d = |ux: f32, uz: f32| -> f32 {
                            let d = Vector::new(ux, 0.0, uz);
                            // Shoulder-width feelers prevent capsule colliders from clipping corners
                            let right = Vector::new(-uz, 0.0, ux) * 0.55;
                            cast_feeler(pos, d)
                                .min(cast_feeler(pos + right, d))
                                .min(cast_feeler(pos - right, d))
                        };
                        let d_center = check_3d(hx, hz);
                        if d_center < feeler_len * 0.92 {
                            let mut best_dir = (hx, hz);
                            let mut best_score = d_center;
                            for deg in [34.0f32, -34.0, 64.0, -64.0, 92.0, -92.0] {
                                let (s, c) = deg.to_radians().sin_cos();
                                let cx = hx * c + hz * s;
                                let cz = -hx * s + hz * c;
                                let clearance = check_3d(cx, cz);
                                let score = clearance - (deg.abs() / 180.0) * 0.20;
                                if score > best_score {
                                    best_score = score;
                                    best_dir = (cx, cz);
                                }
                            }
                            dx = best_dir.0;
                            dz = best_dir.1;
                        }
                    }
                }
            }

            let step_speed = speed.min(dist / dt.max(1e-4));
            let vx = dx * step_speed;
            let vz = dz * step_speed;
            if meta.is_dynamic {
                let vy = if !is_2d && self.gravity.y.abs() > 0.5 {
                    cur_vel.y
                } else {
                    dy * step_speed
                };
                if let Some(rb_mut) = self.rigid_body_set.get_mut(meta.body_handle) {
                    rb_mut.set_linvel(Vector::new(vx, vy, vz), true);
                }
            } else {
                let vy = dy * step_speed;
                let next_pos = Vector::new(pos.x + vx * dt, pos.y + vy * dt, pos.z + vz * dt);
                if let Some(rb_mut) = self.rigid_body_set.get_mut(meta.body_handle) {
                    rb_mut.set_translation(next_pos, true);
                }
            }
            if vx * vx + vz * vz > 0.04 {
                self.visual_facing.insert(entity_id, (-vx).atan2(-vz));
            }
        } else if let Some(dec) = self.decorative_entities.get_mut(&entity_id) {
            let mut dx = target.x - dec.position.x;
            let mut dy = target.y - dec.position.y;
            let mut dz = if is_2d { 0.0 } else { target.z - dec.position.z };
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            if dist > 0.05 {
                let step = (speed * dt).min(dist);
                dx = dx / dist * step;
                dy = dy / dist * step;
                dz = dz / dist * step;
                dec.position.x += dx;
                dec.position.y += dy;
                dec.position.z += dz;
                if dx * dx + dz * dz > 1e-6 {
                    self.visual_facing.insert(entity_id, (-dx).atan2(-dz));
                }
            }
        }
    }

    fn push_vfx(&mut self, kind: &str, pos: AbiVec3, color: [f32; 3], scale: f32) {
        if self.active_vfx.len() >= 64 {
            self.active_vfx.remove(0);
        }
        let ev = VfxEvent {
            kind: kind.to_string(),
            position: pos.to_array(),
            color,
            scale,
            age_secs: 0.0,
        };
        self.active_vfx.push(ev.clone());
        if self.pending_vfx.len() < 64 {
            self.pending_vfx.push(ev);
        }
    }

    fn push_sfx(&mut self, kind: &str, pitch: f32, volume: f32) {
        if self.pending_sfx.len() < 16 {
            self.pending_sfx.push(SfxEvent {
                kind: kind.to_string(),
                pitch,
                volume,
            });
        }
    }
}

fn default_vfx_color(kind: &str) -> [f32; 3] {
    match kind {
        "explosion" => [1.0, 0.50, 0.14],
        "sparks" => [1.0, 0.80, 0.22],
        "smoke" => [0.55, 0.58, 0.64],
        "dust" => [0.78, 0.74, 0.66],
        "ring" => [0.22, 0.85, 0.98],
        "hit" => [0.30, 0.90, 1.0],
        _ => [1.0, 0.75, 0.30],
    }
}

fn parse_vfx_color(s: &str) -> Option<[f32; 3]> {
    let hex = s.trim().strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f32 / 255.0;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f32 / 255.0;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f32 / 255.0;
    Some([r, g, b])
}

fn build_collider(
    prefab: &PrefabConfig,
    mesh: &vsdbox_geom::GeomMesh,
    he: [f32; 3],
) -> ColliderBuilder {
    let hx = he[0].max(0.02);
    let hy = he[1].max(0.02);
    let hz = he[2].max(0.02);
    let c = mesh.aabb().center();
    let offset = Vector::new(c[0], c[1], c[2]);
    let effective_kind = match prefab.collider {
        ColliderKind::Auto
            if matches!(prefab.body, BodyKind::Static) && mesh.triangles.len() > 64 =>
        {
            ColliderKind::Trimesh
        }
        other => other,
    };
    match effective_kind {
        ColliderKind::Sphere => ColliderBuilder::ball(hx.max(hy).max(hz)).translation(offset),
        ColliderKind::Capsule => {
            ColliderBuilder::capsule_y((hy - hx).max(0.05), hx.max(hz)).translation(offset)
        }
        ColliderKind::Convex => {
            let pts: Vec<Vector> = mesh
                .positions
                .iter()
                .map(|p| Vector::new(p[0], p[1], p[2]))
                .collect();
            ColliderBuilder::convex_hull(&pts)
                .unwrap_or_else(|| ColliderBuilder::cuboid(hx, hy, hz).translation(offset))
        }
        ColliderKind::Trimesh => {
            let verts: Vec<Vector> = mesh
                .positions
                .iter()
                .map(|p| Vector::new(p[0], p[1], p[2]))
                .collect();
            let idx = mesh.triangles.clone();
            ColliderBuilder::trimesh(verts, idx)
                .unwrap_or_else(|_| ColliderBuilder::cuboid(hx, hy, hz).translation(offset))
        }
        ColliderKind::Box | ColliderKind::Auto => {
            ColliderBuilder::cuboid(hx, hy, hz).translation(offset)
        }
    }
}

/// Interactive / step-by-step deterministic simulation session used by both `vsdbox-render` and `vsdbox-client`.
pub struct LiveSession {
    game: CompiledGame,
    vm: SandboxVm<RapierHostWorld>,
    tick: u32,
    dt: f32,
}

impl LiveSession {
    pub fn new(game: &CompiledGame, seed: u64) -> Result<Self, SimFailure> {
        Self::new_with_overrides(game, seed, &[])
    }

    pub fn new_with_overrides(
        game: &CompiledGame,
        seed: u64,
        init_overrides: &[(usize, StateDefault)],
    ) -> Result<Self, SimFailure> {
        let host = RapierHostWorld::new(game, seed);
        let mut vm = SandboxVm::new(&game.wasm, game.world.fuel_per_tick, host)
            .map_err(|e| vm_error_to_sim_failure(game, e))?;
        vm.apply_state_overrides(game, init_overrides);
        vm.init().map_err(|e| vm_error_to_sim_failure(game, e))?;
        let dt = 1.0 / (game.world.tick_hz.max(1) as f32);
        Ok(Self {
            game: game.clone(),
            vm,
            tick: 0,
            dt,
        })
    }

    pub fn dt(&self) -> f32 {
        self.dt
    }

    pub fn tick_count(&self) -> u32 {
        self.tick
    }

    pub fn game(&self) -> &CompiledGame {
        &self.game
    }

    pub fn step(&mut self, frame: &InputFrame) -> Result<(), SimFailure> {
        self.vm.host_mut().apply_player_controls(frame);
        self.vm
            .input(frame)
            .map_err(|e| vm_error_to_sim_failure(&self.game, e))?;
        self.vm.host_mut().flush_despawns();

        let (collisions, triggers) = self.vm.host_mut().step_physics();

        for (a, b, imp) in collisions {
            self.vm
                .collide(a, b, imp)
                .map_err(|e| vm_error_to_sim_failure(&self.game, e))?;
            self.vm.host_mut().flush_despawns();
            if self.vm.host().entities.contains_key(&a) && self.vm.host().entities.contains_key(&b) {
                self.vm
                    .collide(b, a, imp)
                    .map_err(|e| vm_error_to_sim_failure(&self.game, e))?;
                self.vm.host_mut().flush_despawns();
            }
        }

        for (zone, other) in triggers {
            self.vm
                .trigger(zone, other)
                .map_err(|e| vm_error_to_sim_failure(&self.game, e))?;
            self.vm.host_mut().flush_despawns();
        }

        self.vm
            .tick(self.dt)
            .map_err(|e| vm_error_to_sim_failure(&self.game, e))?;
        self.vm.host_mut().flush_despawns();
        self.tick += 1;
        Ok(())
    }

    pub fn snapshot(&self) -> SceneSnapshot {
        let (entities, player_pose) = self.vm.host().snapshot_entities();
        SceneSnapshot {
            tick: self.tick,
            sky: self.vm.host().current_sky.clone(),
            weather: self.vm.host().current_weather.clone(),
            entities,
            player_pose,
            hud: self.vm.read_hud(&self.game),
            vfx: self.vm.host().active_vfx.clone(),
            floating_texts: self.vm.host().active_floating_texts.clone(),
            trails: self.vm.host().snapshot_trails(),
            healthbars: self.vm.host().snapshot_healthbars(),
            dialogue: self.vm.host().active_dialogue.clone(),
            toast: self.vm.host().active_toast.clone(),
        }
    }

    /// Drain the latest procedural background music change request (if any).
    pub fn drain_music_event(&mut self) -> Option<MusicEvent> {
        self.vm.host_mut().pending_music.take()
    }

    /// Drain newly emitted VFX bursts and camera shake requests since the last call (for real-time clients).
    pub fn drain_vfx_and_shake(&mut self) -> (Vec<VfxEvent>, Option<ShakeEvent>) {
        let host = self.vm.host_mut();
        let vfx: Vec<VfxEvent> = host.pending_vfx.drain(..).collect();
        let shake = host.pending_shake.take();
        (vfx, shake)
    }

    /// Drain all transient real-time presentation events (VFX, shake, floating text, hitstop ms, SFX).
    pub fn drain_fx_events(
        &mut self,
    ) -> (
        Vec<VfxEvent>,
        Option<ShakeEvent>,
        Vec<FloatingTextEvent>,
        f32,
        Vec<SfxEvent>,
    ) {
        let host = self.vm.host_mut();
        let vfx: Vec<VfxEvent> = host.pending_vfx.drain(..).collect();
        let shake = host.pending_shake.take();
        let texts: Vec<FloatingTextEvent> = host.pending_floating_texts.drain(..).collect();
        let hitstop_ms = host.pending_hitstop_ms;
        host.pending_hitstop_ms = 0.0;
        let sfx: Vec<SfxEvent> = host.pending_sfx.drain(..).collect();
        (vfx, shake, texts, hitstop_ms, sfx)
    }
}

/// Run a scenario's timed inputs up to `target_tick` (or idle inputs if no scenario matches)
/// and return the resulting `SceneSnapshot` for headless rendering.
pub fn simulate_to_tick(
    game: &CompiledGame,
    target_tick: u32,
    scenario_name: Option<&str>,
) -> Result<SceneSnapshot, SimFailure> {
    let sc = match scenario_name {
        Some(n) => game.scenarios.iter().find(|s| s.name == n),
        None => game.scenarios.first(),
    };
    let seed = sc.map(|s| s.seed).unwrap_or(game.world.seed);
    let overrides = sc.map(|s| s.init_overrides.as_slice()).unwrap_or(&[]);
    let mut session = LiveSession::new_with_overrides(game, seed, overrides)?;
    for tick in 0..target_tick {
        let frame = sc
            .map(|s| sample_scenario_input(s, tick))
            .unwrap_or_default();
        session.step(&frame)?;
    }
    Ok(session.snapshot())
}

/// Simulate a scenario once from tick `0..=to_tick` and capture `SceneSnapshot`s every `step_ticks`
/// within `from_tick..=to_tick` for fast headless animated clip generation.
pub fn simulate_clip_snapshots(
    game: &CompiledGame,
    scenario_name: Option<&str>,
    from_tick: u32,
    to_tick: u32,
    step_ticks: u32,
) -> Result<Vec<SceneSnapshot>, SimFailure> {
    let sc = match scenario_name {
        Some(n) => game.scenarios.iter().find(|s| s.name == n),
        None => game.scenarios.first(),
    };
    let seed = sc.map(|s| s.seed).unwrap_or(game.world.seed);
    let overrides = sc.map(|s| s.init_overrides.as_slice()).unwrap_or(&[]);
    let mut session = LiveSession::new_with_overrides(game, seed, overrides)?;
    let step = step_ticks.max(1);
    let mut out = Vec::new();
    if from_tick == 0 {
        out.push(session.snapshot());
    }
    for tick in 0..to_tick {
        let frame = sc
            .map(|s| sample_scenario_input(s, tick))
            .unwrap_or_default();
        session.step(&frame)?;
        let cur = tick + 1;
        if cur >= from_tick && (cur - from_tick) % step == 0 {
            out.push(session.snapshot());
        }
    }
    Ok(out)
}

fn sample_scenario_input(sc: &ScenarioConfig, tick: u32) -> InputFrame {
    let mut f = InputFrame::default();
    for ti in &sc.inputs {
        if tick >= ti.start_tick && tick < ti.end_tick {
            if ti.frame.move_x != 0.0 { f.move_x = ti.frame.move_x; }
            if ti.frame.move_y != 0.0 { f.move_y = ti.frame.move_y; }
            if ti.frame.move_z != 0.0 { f.move_z = ti.frame.move_z; }
            if ti.frame.jump { f.jump = true; }
            if ti.frame.fire { f.fire = true; }
            if ti.frame.use_btn { f.use_btn = true; }
            if ti.frame.alt { f.alt = true; }
        }
    }
    f
}

/// Run all scenarios and fuzz blocks for a compiled `.vsd` game and produce a full `VerifyReport`.
pub fn verify_game(game: &CompiledGame, compile_ms: u64) -> VerifyReport {
    verify_game_with_captures(game, compile_ms, |_, _| {})
}

/// Same as `verify_game`, invoking `on_capture` whenever a scenario hits a declared `capture:` tick.
pub fn verify_game_with_captures(
    game: &CompiledGame,
    compile_ms: u64,
    mut on_capture: impl FnMut(&CaptureConfig, &SceneSnapshot),
) -> VerifyReport {
    let sim_start = Instant::now();
    let mut scenario_reports = Vec::new();
    let mut fuzz_reports = Vec::new();
    let mut all_passed = true;

    for sc in &game.scenarios {
        let rep = run_scenario(game, sc, &mut on_capture);
        if rep.status != "PASS" {
            all_passed = false;
        }
        scenario_reports.push(rep);
    }

    for fz in &game.fuzzes {
        let rep = run_fuzz(game, fz);
        if rep.status != "PASS" {
            all_passed = false;
        }
        fuzz_reports.push(rep);
    }

    let sim_ms = sim_start.elapsed().as_millis() as u64;

    VerifyReport {
        verdict: if all_passed { "PASS" } else { "FAIL" }.to_string(),
        compile_ms,
        sim_ms,
        wasm_bytes: game.wasm.len(),
        geometry: game.geometry_reports.clone(),
        spatial_warnings: game.spatial_warnings.clone(),
        diagnostics: Vec::new(),
        scenarios: scenario_reports,
        fuzz: fuzz_reports,
    }
}

fn run_scenario(
    game: &CompiledGame,
    sc: &ScenarioConfig,
    on_capture: &mut impl FnMut(&CaptureConfig, &SceneSnapshot),
) -> ScenarioReport {
    run_simulation_episode(
        game,
        &sc.name,
        sc.seed,
        &sc.init_overrides,
        sc.ticks,
        &sc.expects,
        &sc.captures,
        |tick| sample_scenario_input(sc, tick),
        on_capture,
    )
}

fn run_fuzz(game: &CompiledGame, fz: &FuzzConfig) -> FuzzReport {
    let mut passed = 0u32;
    let mut max_fuel = 0u64;
    let mut first_failure = None;
    let mut noop_cap = |_: &CaptureConfig, _: &SceneSnapshot| {};

    for run_idx in 0..fz.runs {
        let seed = game.world.seed.wrapping_add(1009 * (run_idx as u64 + 1));
        let mut rng = DetRng::new(seed ^ 0x55aa_55aa);
        let actions = fz.actions.clone();
        let rep = run_simulation_episode(
            game,
            &format!("{}#{}", fz.name, run_idx),
            seed,
            &[],
            fz.ticks,
            &fz.expects,
            &[],
            move |tick| {
                if tick % 15 == 0 {
                    let _ = rng.next_u64();
                }
                let mut f = InputFrame::default();
                for act in &actions {
                    match act.as_str() {
                        "move" => {
                            f.move_x = rng.next_f32() * 2.0 - 1.0;
                            f.move_z = rng.next_f32() * 2.0 - 1.0;
                        }
                        "jump" => f.jump = rng.next_f32() < 0.15,
                        "fire" => f.fire = rng.next_f32() < 0.2,
                        "use" => f.use_btn = rng.next_f32() < 0.1,
                        "alt" => f.alt = rng.next_f32() < 0.1,
                        _ => {}
                    }
                }
                f
            },
            &mut noop_cap,
        );
        max_fuel = max_fuel.max(rep.max_fuel_used);
        if rep.status == "PASS" {
            passed += 1;
        } else if first_failure.is_none() {
            first_failure = Some(rep);
        }
    }

    FuzzReport {
        name: fz.name.clone(),
        status: if passed == fz.runs { "PASS" } else { "FAIL" }.to_string(),
        runs: fz.runs,
        passed,
        max_fuel_used: max_fuel,
        first_failure,
    }
}

#[allow(clippy::too_many_arguments)]
fn run_simulation_episode(
    game: &CompiledGame,
    name: &str,
    seed: u64,
    init_overrides: &[(usize, StateDefault)],
    ticks: u32,
    expects: &[ExpectKind],
    captures: &[CaptureConfig],
    mut input_gen: impl FnMut(u32) -> InputFrame,
    on_capture: &mut impl FnMut(&CaptureConfig, &SceneSnapshot),
) -> ScenarioReport {
    let host = RapierHostWorld::new(game, seed);
    let mut vm = match SandboxVm::new(&game.wasm, game.world.fuel_per_tick, host) {
        Ok(v) => v,
        Err(e) => {
            return ScenarioReport {
                name: name.to_string(),
                status: "FAIL".to_string(),
                ticks_run: 0,
                seed,
                max_fuel_used: 0,
                fail_tick: Some(0),
                error: Some(vm_error_to_sim_failure(game, e)),
                hud: BTreeMap::new(),
                state_hash: "0".to_string(),
            };
        }
    };

    let dt = 1.0 / (game.world.tick_hz.max(1) as f32);
    let mut max_fuel = 0u64;
    let state_bytes = game.state_byte_len();

    vm.apply_state_overrides(game, init_overrides);
    if let Err(e) = vm.init().map(|f| max_fuel = max_fuel.max(f)) {
        return make_fail_report(name, 0, seed, max_fuel, vm_error_to_sim_failure(game, e), &vm, game, state_bytes);
    }

    let mut within_satisfied: HashMap<i32, bool> = HashMap::new();
    for ex in expects {
        if let ExpectKind::Within { expect_id, .. } = ex {
            within_satisfied.insert(*expect_id, false);
        }
    }

    let mut prev_positions: HashMap<u32, AbiVec3> = HashMap::new();
    for ex in expects {
        if let ExpectKind::NoTunneling { entity_id, .. } = ex {
            prev_positions.insert(*entity_id, vm.host().pos(*entity_id));
        }
    }

    for tick in 0..ticks {
        let frame = input_gen(tick);
        vm.host_mut().apply_player_controls(&frame);

        if let Err(e) = vm.input(&frame).map(|f| max_fuel = max_fuel.max(f)) {
            return make_fail_report(name, tick, seed, max_fuel, vm_error_to_sim_failure(game, e), &vm, game, state_bytes);
        }
        vm.host_mut().flush_despawns();

        let (collisions, triggers) = vm.host_mut().step_physics();

        for (a, b, imp) in collisions {
            if let Err(e) = vm.collide(a, b, imp).map(|f| max_fuel = max_fuel.max(f)) {
                return make_fail_report(name, tick, seed, max_fuel, vm_error_to_sim_failure(game, e), &vm, game, state_bytes);
            }
            vm.host_mut().flush_despawns();
            if vm.host().entities.contains_key(&a) && vm.host().entities.contains_key(&b) {
                if let Err(e) = vm.collide(b, a, imp).map(|f| max_fuel = max_fuel.max(f)) {
                    return make_fail_report(name, tick, seed, max_fuel, vm_error_to_sim_failure(game, e), &vm, game, state_bytes);
                }
                vm.host_mut().flush_despawns();
            }
        }

        for (zone, other) in triggers {
            if let Err(e) = vm.trigger(zone, other).map(|f| max_fuel = max_fuel.max(f)) {
                return make_fail_report(name, tick, seed, max_fuel, vm_error_to_sim_failure(game, e), &vm, game, state_bytes);
            }
            vm.host_mut().flush_despawns();
        }

        if let Err(e) = vm.tick(dt).map(|f| max_fuel = max_fuel.max(f)) {
            return make_fail_report(name, tick, seed, max_fuel, vm_error_to_sim_failure(game, e), &vm, game, state_bytes);
        }
        vm.host_mut().flush_despawns();

        // Trigger any scheduled visual captures at this tick
        if !captures.is_empty() {
            let cur_tick = tick + 1;
            if captures.iter().any(|c| c.tick == cur_tick) {
                let (entities, player_pose) = vm.host().snapshot_entities();
                let snap = SceneSnapshot {
                    tick: cur_tick,
                    sky: vm.host().current_sky.clone(),
                    weather: vm.host().current_weather.clone(),
                    entities,
                    player_pose,
                    hud: vm.read_hud(game),
                    vfx: vm.host().active_vfx.clone(),
                    floating_texts: vm.host().active_floating_texts.clone(),
                    trails: vm.host().snapshot_trails(),
                    healthbars: vm.host().snapshot_healthbars(),
                    dialogue: vm.host().active_dialogue.clone(),
                    toast: vm.host().active_toast.clone(),
                };
                for cap in captures {
                    if cap.tick == cur_tick {
                        on_capture(cap, &snap);
                    }
                }
            }
        }

        if let Some(bad_eid) = vm.host().check_nan_transforms() {
            return make_fail_report(
                name,
                tick,
                seed,
                max_fuel,
                SimFailure {
                    code: "E_NAN_TRANSFORM".to_string(),
                    details: format!("entity {} produced NaN/Inf physics state at tick {}", bad_eid, tick),
                    contract: Some("no_nan_transforms".to_string()),
                    line: None,
                    fix_hint: Some("Check division by zero, excessive stiffness, or zero mass".to_string()),
                },
                &vm,
                game,
                state_bytes,
            );
        }

        if let Err(e) = vm.check_invariants().map(|f| max_fuel = max_fuel.max(f)) {
            return make_fail_report(name, tick, seed, max_fuel, vm_error_to_sim_failure(game, e), &vm, game, state_bytes);
        }

        for ex in expects {
            match ex {
                ExpectKind::Within { ticks: limit, expect_id, .. } => {
                    if tick < *limit && !within_satisfied.get(expect_id).copied().unwrap_or(false) {
                        match vm.eval_expect(*expect_id) {
                            Ok(true) => {
                                within_satisfied.insert(*expect_id, true);
                            }
                            Ok(false) => {}
                            Err(e) => {
                                return make_fail_report(name, tick, seed, max_fuel, vm_error_to_sim_failure(game, e), &vm, game, state_bytes);
                            }
                        }
                    }
                }
                ExpectKind::Always { expect_id, line, label } => {
                    match vm.eval_expect(*expect_id) {
                        Ok(true) => {}
                        Ok(false) => {
                            return make_fail_report(
                                name,
                                tick,
                                seed,
                                max_fuel,
                                SimFailure {
                                    code: "E_EXPECT_ALWAYS_FAILED".to_string(),
                                    details: format!("expect `{}` became false at tick {}", label, tick),
                                    contract: Some(label.clone()),
                                    line: Some(*line),
                                    fix_hint: Some("Inspect HUD telemetry and entity positions around this tick".to_string()),
                                },
                                &vm,
                                game,
                                state_bytes,
                            );
                        }
                        Err(e) => {
                            return make_fail_report(name, tick, seed, max_fuel, vm_error_to_sim_failure(game, e), &vm, game, state_bytes);
                        }
                    }
                }
                ExpectKind::NoTunneling { entity_id, entity_name, line } => {
                    let cur = vm.host().pos(*entity_id);
                    if let Some(&prev) = prev_positions.get(entity_id) {
                        if vm.host().check_tunneled(*entity_id, prev, cur) {
                            return make_fail_report(
                                name,
                                tick,
                                seed,
                                max_fuel,
                                SimFailure {
                                    code: "E_TUNNELING_DETECTED".to_string(),
                                    details: format!("entity '{}' tunneled through static geometry between {:?} and {:?}", entity_name, prev.to_array(), cur.to_array()),
                                    contract: Some(format!("no_tunneling({})", entity_name)),
                                    line: Some(*line),
                                    fix_hint: Some("Increase collider thickness, raise tick_hz to 120, or clamp max speed".to_string()),
                                },
                                &vm,
                                game,
                                state_bytes,
                            );
                        }
                    }
                    prev_positions.insert(*entity_id, cur);
                }
                ExpectKind::AllInvariantsHold { .. } => {}
            }
        }
    }

    for ex in expects {
        if let ExpectKind::Within { ticks: limit, expect_id, line, label } = ex {
            if !within_satisfied.get(expect_id).copied().unwrap_or(false) {
                return make_fail_report(
                    name,
                    ticks,
                    seed,
                    max_fuel,
                    SimFailure {
                        code: "E_EXPECT_WITHIN_TIMEOUT".to_string(),
                        details: format!("expect `{}` was never satisfied within {} ticks", label, limit),
                        contract: Some(label.clone()),
                        line: Some(*line),
                        fix_hint: Some("Check final HUD state, forces/velocities, or trigger placement".to_string()),
                    },
                    &vm,
                    game,
                    state_bytes,
                );
            }
        }
    }

    let hash = vm.state_hash(state_bytes) ^ vm.host().physics_hash();
    ScenarioReport {
        name: name.to_string(),
        status: "PASS".to_string(),
        ticks_run: ticks,
        seed,
        max_fuel_used: max_fuel,
        fail_tick: None,
        error: None,
        hud: vm.read_hud(game),
        state_hash: format!("{:016x}", hash),
    }
}

fn make_fail_report(
    name: &str,
    tick: u32,
    seed: u64,
    max_fuel: u64,
    err: SimFailure,
    vm: &SandboxVm<RapierHostWorld>,
    game: &CompiledGame,
    state_bytes: usize,
) -> ScenarioReport {
    let hash = vm.state_hash(state_bytes) ^ vm.host().physics_hash();
    ScenarioReport {
        name: name.to_string(),
        status: "FAIL".to_string(),
        ticks_run: tick,
        seed,
        max_fuel_used: max_fuel,
        fail_tick: Some(tick),
        error: Some(err),
        hud: vm.read_hud(game),
        state_hash: format!("{:016x}", hash),
    }
}

fn vm_error_to_sim_failure(game: &CompiledGame, err: VmError) -> SimFailure {
    match err {
        VmError::OutOfFuel { budget } => SimFailure {
            code: "E_FUEL_EXCEEDED".to_string(),
            details: format!("tick exceeded fuel_per_tick budget ({})", budget),
            contract: Some("within_fuel_budget".to_string()),
            line: None,
            fix_hint: Some("Reduce loop iterations per tick or raise `world.fuel_per_tick`".to_string()),
        },
        VmError::Contract(cf) => {
            if cf.code == abi_codes::ERR_BOUNDS_EXCEEDED {
                return SimFailure {
                    code: "E_BOUNDS_EXCEEDED".to_string(),
                    details: format!("list index out of bounds at line {}", cf.line),
                    contract: Some("list_bounds".to_string()),
                    line: Some(cf.line),
                    fix_hint: Some("Check `0 <= i && i < list.len()` before calling `get`, `set`, or `remove_swap`".to_string()),
                };
            }
            let meta = game.contracts.iter().find(|c| c.id == cf.contract_id);
            let cname = meta.map(|m| m.name.clone()).unwrap_or_else(|| format!("contract#{}", cf.contract_id));
            let code = match cf.code {
                abi_codes::ERR_REQUIRES_FAILED => "E_REQUIRES_FAILED",
                abi_codes::ERR_ENSURES_FAILED => "E_ENSURES_FAILED",
                _ => "E_INVARIANT_FAILED",
            };
            SimFailure {
                code: code.to_string(),
                details: format!("contract '{}' failed at line {}", cname, cf.line),
                contract: Some(cname),
                line: Some(cf.line),
                fix_hint: Some("Fix the logic or caller arguments to satisfy the contract".to_string()),
            }
        }
        VmError::Compile(msg) | VmError::Trap(msg) => SimFailure {
            code: "E_WASM_TRAP".to_string(),
            details: msg,
            contract: None,
            line: None,
            fix_hint: None,
        },
    }
}
