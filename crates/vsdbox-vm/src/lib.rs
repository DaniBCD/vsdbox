use std::collections::BTreeMap;
use vsdbox_abi::{mem_layout, InputFrame, TelemetryValue, Vec3};
use vsdbox_dsl::ir::{CompiledGame, ListElemType, StateDefault, StateSlotType};
use wasmtime::{Caller, Config, Engine, Instance, Linker, Memory, Module, Store, Trap, TypedFunc};

/// Result of a deterministic 3D raycast query.
#[derive(Debug, Clone, Copy)]
pub struct RayHit {
    pub entity_id: u32,
    pub dist: f32,
    pub point: Vec3,
    pub normal: Vec3,
}

/// Host-side simulation interface exposed deterministically to sandboxed WASM mods.
pub trait HostWorld: Send + 'static {
    fn pos(&self, entity_id: u32) -> Vec3;
    fn vel(&self, entity_id: u32) -> Vec3;
    fn rot(&self, entity_id: u32) -> Vec3;
    fn set_pos(&mut self, entity_id: u32, pos: Vec3);
    fn set_vel(&mut self, entity_id: u32, vel: Vec3);
    fn set_rot(&mut self, entity_id: u32, rot_deg: Vec3);
    fn apply_force(&mut self, entity_id: u32, force: Vec3);
    fn apply_impulse(&mut self, entity_id: u32, impulse: Vec3);
    fn set_gravity(&mut self, g: Vec3);
    fn set_wheel_drive(&mut self, joint_id: u32, torque: f32, steer_deg: f32);
    fn spawn(&mut self, prefab_id: u32, pos: Vec3, rot_deg: Vec3) -> u32;
    fn despawn(&mut self, entity_id: u32);
    fn load_group(&mut self, group_id: u32);
    fn unload_group(&mut self, group_id: u32);
    fn has_tag(&self, entity_id: u32, tag_str_id: i32) -> bool;
    fn rand_f32(&mut self) -> f32;
    fn raycast(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<RayHit>;
    fn explode(&mut self, center: Vec3, radius: f32, force: f32) -> i32;
    fn count_in_radius(&self, center: Vec3, radius: f32, tag_str_id: i32) -> i32;
    fn find_in_radius(&self, center: Vec3, radius: f32, tag_str_id: i32) -> u32;
    fn vfx(&mut self, kind_str_id: i32, pos: Vec3, color_str_id: i32, scale: f32);
    fn camera_shake(&mut self, intensity: f32, duration: f32);
    fn floating_text(&mut self, text_str_id: i32, pos: Vec3, color_str_id: i32);
    fn hitstop(&mut self, ms: f32);
    fn sfx(&mut self, kind_str_id: i32, pitch: f32, volume: f32);
    fn play_anim(&mut self, entity_id: u32, anim_str_id: i32);
    fn set_healthbar(&mut self, entity_id: u32, cur: f32, max: f32, color_str_id: i32);
    fn has_los(&self, from: Vec3, to: Vec3) -> bool;
    fn move_towards(&mut self, entity_id: u32, target: Vec3, speed: f32);
    fn steer_avoid(&mut self, entity_id: u32, target: Vec3, speed: f32, avoid_dist: f32);
    fn set_sky(&mut self, sky_str_id: i32);
    fn set_weather(&mut self, weather_str_id: i32);
    fn music(&mut self, track_str_id: i32, volume: f32);
    fn dialogue(&mut self, speaker_str_id: i32, text_str_id: i32, duration: f32);
    fn toast(&mut self, text_str_id: i32, duration: f32);
}

#[derive(Debug, Clone)]
pub struct ContractFailure {
    pub code: i32,
    pub contract_id: i32,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub enum VmError {
    Compile(String),
    OutOfFuel { budget: u64 },
    Contract(ContractFailure),
    Trap(String),
}

struct VmState<H: HostWorld> {
    host: H,
    last_failure: Option<ContractFailure>,
}

/// Deterministic, fuel-metered Wasmtime sandbox running a compiled `.vsd` WASM module.
pub struct SandboxVm<H: HostWorld> {
    store: Store<VmState<H>>,
    memory: Memory,
    fuel_budget: u64,
    fn_init: TypedFunc<(), i32>,
    fn_tick: TypedFunc<f32, i32>,
    fn_input: TypedFunc<(), i32>,
    fn_collide: TypedFunc<(i32, i32, f32), i32>,
    fn_trigger: TypedFunc<(i32, i32), i32>,
    fn_invariants: TypedFunc<(), i32>,
    fn_eval_expect: TypedFunc<i32, i32>,
}

impl<H: HostWorld> SandboxVm<H> {
    pub fn new(wasm_bytes: &[u8], fuel_budget: u64, host: H) -> Result<Self, VmError> {
        let mut config = Config::new();
        config.consume_fuel(true);
        config.cranelift_nan_canonicalization(true);
        let engine = Engine::new(&config).map_err(|e| VmError::Compile(e.to_string()))?;
        let module = Module::new(&engine, wasm_bytes).map_err(|e| VmError::Compile(e.to_string()))?;

        let mut linker: Linker<VmState<H>> = Linker::new(&engine);

        linker
            .func_wrap(
                "env",
                "host_fail",
                |mut caller: Caller<'_, VmState<H>>, code: i32, cid: i32, line: i32| {
                    caller.data_mut().last_failure = Some(ContractFailure {
                        code,
                        contract_id: cid,
                        line: line.max(0) as usize,
                    });
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap("env", "host_pos", |mut caller: Caller<'_, VmState<H>>, eid: i32| {
                let v = caller.data().host.pos(eid.max(0) as u32);
                write_scratch_vec3(&mut caller, v);
            })
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap("env", "host_vel", |mut caller: Caller<'_, VmState<H>>, eid: i32| {
                let v = caller.data().host.vel(eid.max(0) as u32);
                write_scratch_vec3(&mut caller, v);
            })
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_set_pos",
                |mut caller: Caller<'_, VmState<H>>, eid: i32, x: f32, y: f32, z: f32| {
                    caller.data_mut().host.set_pos(eid.max(0) as u32, Vec3::new(x, y, z));
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_set_vel",
                |mut caller: Caller<'_, VmState<H>>, eid: i32, x: f32, y: f32, z: f32| {
                    caller.data_mut().host.set_vel(eid.max(0) as u32, Vec3::new(x, y, z));
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_apply_force",
                |mut caller: Caller<'_, VmState<H>>, eid: i32, x: f32, y: f32, z: f32| {
                    caller.data_mut().host.apply_force(eid.max(0) as u32, Vec3::new(x, y, z));
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_apply_impulse",
                |mut caller: Caller<'_, VmState<H>>, eid: i32, x: f32, y: f32, z: f32| {
                    caller.data_mut().host.apply_impulse(eid.max(0) as u32, Vec3::new(x, y, z));
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_set_gravity",
                |mut caller: Caller<'_, VmState<H>>, x: f32, y: f32, z: f32| {
                    caller.data_mut().host.set_gravity(Vec3::new(x, y, z));
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_set_wheel_drive",
                |mut caller: Caller<'_, VmState<H>>, jid: i32, torque: f32, steer: f32| {
                    caller.data_mut().host.set_wheel_drive(jid.max(0) as u32, torque, steer);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_spawn",
                |mut caller: Caller<'_, VmState<H>>, pid: i32, px: f32, py: f32, pz: f32, rx: f32, ry: f32, rz: f32| -> i32 {
                    caller.data_mut().host.spawn(
                        pid.max(0) as u32,
                        Vec3::new(px, py, pz),
                        Vec3::new(rx, ry, rz),
                    ) as i32
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_despawn",
                |mut caller: Caller<'_, VmState<H>>, eid: i32| {
                    caller.data_mut().host.despawn(eid.max(0) as u32);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_has_tag",
                |caller: Caller<'_, VmState<H>>, eid: i32, tag_id: i32| -> i32 {
                    if caller.data().host.has_tag(eid.max(0) as u32, tag_id) {
                        1
                    } else {
                        0
                    }
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap("env", "host_rand_f32", |mut caller: Caller<'_, VmState<H>>| -> f32 {
                caller.data_mut().host.rand_f32()
            })
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap("env", "host_rot", |mut caller: Caller<'_, VmState<H>>, eid: i32| {
                let v = caller.data().host.rot(eid.max(0) as u32);
                write_scratch_vec3(&mut caller, v);
            })
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_set_rot",
                |mut caller: Caller<'_, VmState<H>>, eid: i32, rx: f32, ry: f32, rz: f32| {
                    caller
                        .data_mut()
                        .host
                        .set_rot(eid.max(0) as u32, Vec3::new(rx, ry, rz));
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_raycast",
                |mut caller: Caller<'_, VmState<H>>,
                 ox: f32,
                 oy: f32,
                 oz: f32,
                 dx: f32,
                 dy: f32,
                 dz: f32,
                 max_dist: f32|
                 -> i32 {
                    if let Some(hit) = caller.data().host.raycast(
                        Vec3::new(ox, oy, oz),
                        Vec3::new(dx, dy, dz),
                        max_dist,
                    ) {
                        write_ray_hit(&mut caller, hit);
                        1
                    } else {
                        0
                    }
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_load_group",
                |mut caller: Caller<'_, VmState<H>>, gid: i32| {
                    caller.data_mut().host.load_group(gid.max(0) as u32);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_unload_group",
                |mut caller: Caller<'_, VmState<H>>, gid: i32| {
                    caller.data_mut().host.unload_group(gid.max(0) as u32);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap("env", "host_sin", |x: f32| -> f32 { libm::sinf(x) })
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap("env", "host_cos", |x: f32| -> f32 { libm::cosf(x) })
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap("env", "host_atan2", |y: f32, x: f32| -> f32 {
                libm::atan2f(y, x)
            })
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_explode",
                |mut caller: Caller<'_, VmState<H>>,
                 cx: f32,
                 cy: f32,
                 cz: f32,
                 radius: f32,
                 force: f32|
                 -> i32 {
                    caller
                        .data_mut()
                        .host
                        .explode(Vec3::new(cx, cy, cz), radius, force)
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_count_in_radius",
                |caller: Caller<'_, VmState<H>>,
                 cx: f32,
                 cy: f32,
                 cz: f32,
                 radius: f32,
                 tag_id: i32|
                 -> i32 {
                    caller
                        .data()
                        .host
                        .count_in_radius(Vec3::new(cx, cy, cz), radius, tag_id)
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_find_in_radius",
                |caller: Caller<'_, VmState<H>>,
                 cx: f32,
                 cy: f32,
                 cz: f32,
                 radius: f32,
                 tag_id: i32|
                 -> i32 {
                    caller
                        .data()
                        .host
                        .find_in_radius(Vec3::new(cx, cy, cz), radius, tag_id) as i32
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_vfx",
                |mut caller: Caller<'_, VmState<H>>,
                 kind_id: i32,
                 x: f32,
                 y: f32,
                 z: f32,
                 color_id: i32,
                 scale: f32| {
                    caller
                        .data_mut()
                        .host
                        .vfx(kind_id, Vec3::new(x, y, z), color_id, scale);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_camera_shake",
                |mut caller: Caller<'_, VmState<H>>, intensity: f32, duration: f32| {
                    caller.data_mut().host.camera_shake(intensity, duration);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_floating_text",
                |mut caller: Caller<'_, VmState<H>>,
                 text_id: i32,
                 x: f32,
                 y: f32,
                 z: f32,
                 color_id: i32| {
                    caller
                        .data_mut()
                        .host
                        .floating_text(text_id, Vec3::new(x, y, z), color_id);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_hitstop",
                |mut caller: Caller<'_, VmState<H>>, ms: f32| {
                    caller.data_mut().host.hitstop(ms);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_sfx",
                |mut caller: Caller<'_, VmState<H>>, kind_id: i32, pitch: f32, volume: f32| {
                    caller.data_mut().host.sfx(kind_id, pitch, volume);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_play_anim",
                |mut caller: Caller<'_, VmState<H>>, eid: i32, anim_id: i32| {
                    caller.data_mut().host.play_anim(eid.max(0) as u32, anim_id);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_set_healthbar",
                |mut caller: Caller<'_, VmState<H>>, eid: i32, cur: f32, max: f32, color_id: i32| {
                    caller
                        .data_mut()
                        .host
                        .set_healthbar(eid.max(0) as u32, cur, max, color_id);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_has_los",
                |caller: Caller<'_, VmState<H>>,
                 fx: f32,
                 fy: f32,
                 fz: f32,
                 tx: f32,
                 ty: f32,
                 tz: f32|
                 -> i32 {
                    if caller
                        .data()
                        .host
                        .has_los(Vec3::new(fx, fy, fz), Vec3::new(tx, ty, tz))
                    {
                        1
                    } else {
                        0
                    }
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_move_towards",
                |mut caller: Caller<'_, VmState<H>>, eid: i32, tx: f32, ty: f32, tz: f32, speed: f32| {
                    caller
                        .data_mut()
                        .host
                        .move_towards(eid.max(0) as u32, Vec3::new(tx, ty, tz), speed);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_steer_avoid",
                |mut caller: Caller<'_, VmState<H>>,
                 eid: i32,
                 tx: f32,
                 ty: f32,
                 tz: f32,
                 speed: f32,
                 avoid_dist: f32| {
                    caller.data_mut().host.steer_avoid(
                        eid.max(0) as u32,
                        Vec3::new(tx, ty, tz),
                        speed,
                        avoid_dist,
                    );
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_set_sky",
                |mut caller: Caller<'_, VmState<H>>, sky_id: i32| {
                    caller.data_mut().host.set_sky(sky_id);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_set_weather",
                |mut caller: Caller<'_, VmState<H>>, weather_id: i32| {
                    caller.data_mut().host.set_weather(weather_id);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_music",
                |mut caller: Caller<'_, VmState<H>>, track_id: i32, volume: f32| {
                    caller.data_mut().host.music(track_id, volume);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_dialogue",
                |mut caller: Caller<'_, VmState<H>>,
                 speaker_id: i32,
                 text_id: i32,
                 duration: f32| {
                    caller
                        .data_mut()
                        .host
                        .dialogue(speaker_id, text_id, duration);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        linker
            .func_wrap(
                "env",
                "host_toast",
                |mut caller: Caller<'_, VmState<H>>, text_id: i32, duration: f32| {
                    caller.data_mut().host.toast(text_id, duration);
                },
            )
            .map_err(|e| VmError::Compile(e.to_string()))?;

        let mut store = Store::new(
            &engine,
            VmState {
                host,
                last_failure: None,
            },
        );
        store
            .set_fuel(fuel_budget)
            .map_err(|e| VmError::Compile(e.to_string()))?;

        let instance: Instance = linker
            .instantiate(&mut store, &module)
            .map_err(|e| VmError::Compile(e.to_string()))?;

        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or_else(|| VmError::Compile("WASM module missing exported memory".to_string()))?;

        let fn_init = instance
            .get_typed_func(&mut store, "vsd_init")
            .map_err(|e| VmError::Compile(e.to_string()))?;
        let fn_tick = instance
            .get_typed_func(&mut store, "vsd_tick")
            .map_err(|e| VmError::Compile(e.to_string()))?;
        let fn_input = instance
            .get_typed_func(&mut store, "vsd_input")
            .map_err(|e| VmError::Compile(e.to_string()))?;
        let fn_collide = instance
            .get_typed_func(&mut store, "vsd_collide")
            .map_err(|e| VmError::Compile(e.to_string()))?;
        let fn_trigger = instance
            .get_typed_func(&mut store, "vsd_trigger")
            .map_err(|e| VmError::Compile(e.to_string()))?;
        let fn_invariants = instance
            .get_typed_func(&mut store, "vsd_check_invariants")
            .map_err(|e| VmError::Compile(e.to_string()))?;
        let fn_eval_expect = instance
            .get_typed_func(&mut store, "vsd_eval_expect")
            .map_err(|e| VmError::Compile(e.to_string()))?;

        Ok(Self {
            store,
            memory,
            fuel_budget,
            fn_init,
            fn_tick,
            fn_input,
            fn_collide,
            fn_trigger,
            fn_invariants,
            fn_eval_expect,
        })
    }

    pub fn host(&self) -> &H {
        &self.store.data().host
    }

    pub fn host_mut(&mut self) -> &mut H {
        &mut self.store.data_mut().host
    }

    fn run_metered<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, wasmtime::Error>) -> Result<(T, u64), VmError> {
        self.store.data_mut().last_failure = None;
        let _ = self.store.set_fuel(self.fuel_budget);
        match f(self) {
            Ok(v) => {
                let rem = self.store.get_fuel().unwrap_or(0);
                let used = self.fuel_budget.saturating_sub(rem);
                Ok((v, used))
            }
            Err(err) => {
                if let Some(cf) = self.store.data_mut().last_failure.take() {
                    return Err(VmError::Contract(cf));
                }
                if err.downcast_ref::<Trap>() == Some(&Trap::OutOfFuel) {
                    return Err(VmError::OutOfFuel { budget: self.fuel_budget });
                }
                Err(VmError::Trap(err.to_string()))
            }
        }
    }

    pub fn init(&mut self) -> Result<u64, VmError> {
        let (_, fuel) = self.run_metered(|vm| vm.fn_init.call(&mut vm.store, ()))?;
        Ok(fuel)
    }

    pub fn input(&mut self, frame: &InputFrame) -> Result<u64, VmError> {
        let base = mem_layout::INPUT_BASE as usize;
        let mut buf = [0u8; 36];
        buf[0..4].copy_from_slice(&frame.move_x.to_le_bytes());
        buf[4..8].copy_from_slice(&frame.move_y.to_le_bytes());
        buf[8..12].copy_from_slice(&frame.move_z.to_le_bytes());
        buf[12..16].copy_from_slice(&frame.look_yaw.to_le_bytes());
        buf[16..20].copy_from_slice(&frame.look_pitch.to_le_bytes());
        buf[20..24].copy_from_slice(&(if frame.jump { 1i32 } else { 0 }).to_le_bytes());
        buf[24..28].copy_from_slice(&(if frame.fire { 1i32 } else { 0 }).to_le_bytes());
        buf[28..32].copy_from_slice(&(if frame.use_btn { 1i32 } else { 0 }).to_le_bytes());
        buf[32..36].copy_from_slice(&(if frame.alt { 1i32 } else { 0 }).to_le_bytes());
        let _ = self.memory.write(&mut self.store, base, &buf);

        let (_, fuel) = self.run_metered(|vm| vm.fn_input.call(&mut vm.store, ()))?;
        Ok(fuel)
    }

    pub fn tick(&mut self, dt: f32) -> Result<u64, VmError> {
        let (_, fuel) = self.run_metered(|vm| vm.fn_tick.call(&mut vm.store, dt))?;
        Ok(fuel)
    }

    pub fn collide(&mut self, a: u32, b: u32, impulse: f32) -> Result<u64, VmError> {
        let (_, fuel) = self.run_metered(|vm| vm.fn_collide.call(&mut vm.store, (a as i32, b as i32, impulse)))?;
        Ok(fuel)
    }

    pub fn trigger(&mut self, zone: u32, other: u32) -> Result<u64, VmError> {
        let (_, fuel) = self.run_metered(|vm| vm.fn_trigger.call(&mut vm.store, (zone as i32, other as i32)))?;
        Ok(fuel)
    }

    pub fn check_invariants(&mut self) -> Result<u64, VmError> {
        let (_, fuel) = self.run_metered(|vm| vm.fn_invariants.call(&mut vm.store, ()))?;
        Ok(fuel)
    }

    pub fn eval_expect(&mut self, expect_id: i32) -> Result<bool, VmError> {
        let (v, _) = self.run_metered(|vm| vm.fn_eval_expect.call(&mut vm.store, expect_id))?;
        Ok(v != 0)
    }

    /// Pre-populate all state slot defaults + scenario `init` overrides in WASM linear memory
    /// and set `STATE_INIT_FLAG = 1` so `vsd_init` preserves them when running `on_init`.
    pub fn apply_state_overrides(
        &mut self,
        game: &CompiledGame,
        overrides: &[(usize, StateDefault)],
    ) {
        if overrides.is_empty() {
            return;
        }
        let data = self.memory.data_mut(&mut self.store);
        let write_val = |buf: &mut [u8], off: usize, val: &StateDefault| match val {
            StateDefault::I32(v) => {
                if off + 4 <= buf.len() {
                    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
            StateDefault::Bool(b) => {
                if off + 4 <= buf.len() {
                    buf[off..off + 4].copy_from_slice(&(if *b { 1i32 } else { 0i32 }).to_le_bytes());
                }
            }
            StateDefault::Str(id) => {
                if off + 4 <= buf.len() {
                    buf[off..off + 4].copy_from_slice(&id.to_le_bytes());
                }
            }
            StateDefault::Entity(id) => {
                if off + 4 <= buf.len() {
                    buf[off..off + 4].copy_from_slice(&(*id as i32).to_le_bytes());
                }
            }
            StateDefault::F32(v) => {
                if off + 4 <= buf.len() {
                    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
            StateDefault::Vec3(arr) => {
                if off + 12 <= buf.len() {
                    buf[off..off + 4].copy_from_slice(&arr[0].to_le_bytes());
                    buf[off + 4..off + 8].copy_from_slice(&arr[1].to_le_bytes());
                    buf[off + 8..off + 12].copy_from_slice(&arr[2].to_le_bytes());
                }
            }
            StateDefault::EmptyList => {
                if off + 4 <= buf.len() {
                    buf[off..off + 4].copy_from_slice(&0i32.to_le_bytes());
                }
            }
        };

        for slot in &game.state_slots {
            write_val(data, slot.offset as usize, &slot.default);
        }
        for (slot_idx, val) in overrides {
            if let Some(slot) = game.state_slots.get(*slot_idx) {
                write_val(data, slot.offset as usize, val);
            }
        }
        let flag_off = mem_layout::STATE_INIT_FLAG as usize;
        if flag_off + 4 <= data.len() {
            data[flag_off..flag_off + 4].copy_from_slice(&1i32.to_le_bytes());
        }
    }

    /// Read all `@hud` state fields directly from WASM linear memory.
    pub fn read_hud(&self, game: &CompiledGame) -> BTreeMap<String, TelemetryValue> {
        let mut out = BTreeMap::new();
        let data = self.memory.data(&self.store);
        for slot in &game.state_slots {
            if !slot.hud {
                continue;
            }
            let off = slot.offset as usize;
            if off + 4 > data.len() {
                continue;
            }
            let val = match slot.ty {
                StateSlotType::I32 => {
                    TelemetryValue::I32(i32::from_le_bytes(data[off..off + 4].try_into().unwrap()))
                }
                StateSlotType::F32 => {
                    let v = f32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                    TelemetryValue::F32((v * 1000.0).round() / 1000.0)
                }
                StateSlotType::Bool => {
                    TelemetryValue::Bool(i32::from_le_bytes(data[off..off + 4].try_into().unwrap()) != 0)
                }
                StateSlotType::Str => {
                    let sid = i32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                    TelemetryValue::Str(game.string_by_id(sid).to_string())
                }
                StateSlotType::Entity => {
                    TelemetryValue::I32(i32::from_le_bytes(data[off..off + 4].try_into().unwrap()))
                }
                StateSlotType::Vec3 => {
                    if off + 12 <= data.len() {
                        let x = f32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                        let y = f32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap());
                        let z = f32::from_le_bytes(data[off + 8..off + 12].try_into().unwrap());
                        TelemetryValue::Vec3([x, y, z])
                    } else {
                        TelemetryValue::Vec3([0.0; 3])
                    }
                }
                StateSlotType::List(elem_ty, cap) => {
                    let raw_len = i32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                    let len = raw_len.clamp(0, cap as i32) as usize;
                    let stride = elem_ty.byte_size() as usize;
                    let mut items = Vec::with_capacity(len);
                    for i in 0..len {
                        let eoff = off + 4 + i * stride;
                        if eoff + stride > data.len() {
                            break;
                        }
                        let item = match elem_ty {
                            ListElemType::I32 | ListElemType::Entity => TelemetryValue::I32(
                                i32::from_le_bytes(data[eoff..eoff + 4].try_into().unwrap()),
                            ),
                            ListElemType::F32 => {
                                let v = f32::from_le_bytes(data[eoff..eoff + 4].try_into().unwrap());
                                TelemetryValue::F32((v * 1000.0).round() / 1000.0)
                            }
                            ListElemType::Bool => TelemetryValue::Bool(
                                i32::from_le_bytes(data[eoff..eoff + 4].try_into().unwrap()) != 0,
                            ),
                            ListElemType::Str => {
                                let sid = i32::from_le_bytes(data[eoff..eoff + 4].try_into().unwrap());
                                TelemetryValue::Str(game.string_by_id(sid).to_string())
                            }
                            ListElemType::Vec3 => {
                                let x = f32::from_le_bytes(data[eoff..eoff + 4].try_into().unwrap());
                                let y = f32::from_le_bytes(data[eoff + 4..eoff + 8].try_into().unwrap());
                                let z = f32::from_le_bytes(data[eoff + 8..eoff + 12].try_into().unwrap());
                                TelemetryValue::Vec3([x, y, z])
                            }
                        };
                        items.push(item);
                    }
                    TelemetryValue::List(items)
                }
            };
            out.insert(slot.name.clone(), val);
        }
        out
    }

    /// Deterministic FNV-1a 64-bit hash of the state region in WASM memory.
    pub fn state_hash(&self, state_bytes: usize) -> u64 {
        let data = self.memory.data(&self.store);
        let start = mem_layout::STATE_BASE as usize;
        let end = (start + state_bytes).min(data.len());
        let mut h: u64 = 0xcbf29ce484222325;
        for &b in &data[start..end] {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }
}

fn write_scratch_vec3<H: HostWorld>(caller: &mut Caller<'_, VmState<H>>, v: Vec3) {
    if let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) {
        let mut buf = [0u8; 12];
        buf[0..4].copy_from_slice(&v.x.to_le_bytes());
        buf[4..8].copy_from_slice(&v.y.to_le_bytes());
        buf[8..12].copy_from_slice(&v.z.to_le_bytes());
        let _ = mem.write(caller, mem_layout::SCRATCH_BASE as usize, &buf);
    }
}

fn write_ray_hit<H: HostWorld>(caller: &mut Caller<'_, VmState<H>>, hit: RayHit) {
    if let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) {
        let mut buf = [0u8; 32];
        buf[0..4].copy_from_slice(&(hit.entity_id as i32).to_le_bytes());
        buf[4..8].copy_from_slice(&hit.dist.to_le_bytes());
        buf[8..12].copy_from_slice(&hit.point.x.to_le_bytes());
        buf[12..16].copy_from_slice(&hit.point.y.to_le_bytes());
        buf[16..20].copy_from_slice(&hit.point.z.to_le_bytes());
        buf[20..24].copy_from_slice(&hit.normal.x.to_le_bytes());
        buf[24..28].copy_from_slice(&hit.normal.y.to_le_bytes());
        buf[28..32].copy_from_slice(&hit.normal.z.to_le_bytes());
        let _ = mem.write(caller, mem_layout::RAY_HIT_BASE as usize, &buf);
    }
}
