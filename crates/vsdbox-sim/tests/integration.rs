use std::path::Path;
use vsdbox_dsl::compile_source;
use vsdbox_sim::verify_game;

fn load_example(rel: &str) -> String {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = manifest.join("../../").join(rel);
    std::fs::read_to_string(&path).expect("failed to read example .vsd")
}

#[test]
fn all_seven_reference_microgames_pass_and_are_deterministic() {
    for rel in [
        "examples/01_physics_car.vsd",
        "examples/02_gravity_puzzle.vsd",
        "examples/03_arena_fps.vsd",
        "examples/04_platformer_parkour.vsd",
        "examples/05_demolition_bowling.vsd",
        "examples/06_neon_horizon_endless.vsd",
        "examples/07_cs_dust_tactical.vsd",
    ] {
        let src = load_example(rel);
        let game = compile_source(&src, Some(rel)).expect("example should compile cleanly");
        assert!(!game.wasm.is_empty());

        let r1 = verify_game(&game, 0);
        let r2 = verify_game(&game, 0);
        assert_eq!(r1.verdict, "PASS", "{} failed: {:?}", rel, r1);
        assert_eq!(r2.verdict, "PASS");

        // Bit-for-bit determinism across independent runs
        for (s1, s2) in r1.scenarios.iter().zip(r2.scenarios.iter()) {
            assert_eq!(s1.state_hash, s2.state_hash, "non-deterministic state hash in {}", rel);
        }
    }
}

#[test]
fn rejects_unbounded_while_loops_statically() {
    let src = r#"
world { title: "Bad Loop" tick_hz: 60 }
on_tick(dt) {
  while true { }
}
"#;
    let err = compile_source(src, Some("bad_loop.vsd")).expect_err("while loop must be rejected");
    assert_eq!(err[0].code, "E_UNBOUNDED_LOOP");
}

#[test]
fn rejects_recursion_statically() {
    let src = r#"
world { title: "Recursion" tick_hz: 60 }
fn f(x: i32) -> i32 { f(x) }
"#;
    let err = compile_source(src, Some("rec.vsd")).expect_err("recursion must be rejected");
    assert_eq!(err[0].code, "E_RECURSION_FORBIDDEN");
}

#[test]
fn catches_requires_contract_violation_at_runtime() {
    let src = r#"
world { title: "ReqFail" tick_hz: 60 }
state { @hud x: i32 = 0 }
fn positive_only(v: i32) -> i32
  requires v > 0
  ensures result == v
{
  v
}
on_tick(dt) {
  state.x = positive_only(-5)
}
scenario check_req {
  seed: 1
  ticks: 5
  expect: [ always => state.x >= 0 ]
}
"#;
    let game = compile_source(src, Some("req.vsd")).expect("should compile");
    let rep = verify_game(&game, 0);
    assert_eq!(rep.verdict, "FAIL");
    let err = rep.scenarios[0].error.as_ref().expect("expected failure");
    assert_eq!(err.code, "E_REQUIRES_FAILED");
}

#[test]
fn catches_ensures_contract_violation_at_runtime() {
    let src = r#"
world { title: "EnsFail" tick_hz: 60 }
state { @hud x: i32 = 0 }
fn broken_abs(v: i32) -> i32
  ensures result >= 0
{
  v
}
on_tick(dt) {
  state.x = broken_abs(-3)
}
scenario check_ens {
  seed: 1
  ticks: 5
  expect: [ always => state.x >= 0 ]
}
"#;
    let game = compile_source(src, Some("ens.vsd")).expect("should compile");
    let rep = verify_game(&game, 0);
    assert_eq!(rep.verdict, "FAIL");
    let err = rep.scenarios[0].error.as_ref().expect("expected failure");
    assert_eq!(err.code, "E_ENSURES_FAILED");
}

#[test]
fn catches_fuel_budget_exceeded() {
    let src = r#"
world { title: "FuelFail" tick_hz: 60 fuel_per_tick: 1000 }
state { @hud sum: i32 = 0 }
on_tick(dt) {
  for i in 0..5000 {
    state.sum = state.sum + i
  }
}
scenario check_fuel {
  seed: 1
  ticks: 2
  expect: [ always => state.sum >= 0 ]
}
"#;
    let game = compile_source(src, Some("fuel.vsd")).expect("should compile");
    let rep = verify_game(&game, 0);
    assert_eq!(rep.verdict, "FAIL");
    let err = rep.scenarios[0].error.as_ref().expect("expected failure");
    assert_eq!(err.code, "E_FUEL_EXCEEDED");
}

#[test]
fn dsl_v02_casts_trig_and_vec3_math_are_deterministic() {
    let src = r#"
world { title: "MathV02" tick_hz: 60 }
state {
  @hud ok: bool = false
  @hud sum: f32 = 0.0
  @hud int_val: i32 = 0
}
on_init {
  let a = f32(3)
  let b = f32(4)
  let hyp = sqrt(a * a + b * b)
  let s = sin(0.0)
  let c = cos(0.0)
  let ang = atan2(1.0, 1.0)
  let fl = floor(3.7)
  let ce = ceil(3.2)
  let u = (1.0, 0.0, 0.0)
  let v = (0.0, 1.0, 0.0)
  let cr = cross(u, v)
  let dp = dot(u, v)
  let dd = u.dist(v)
  state.int_val = i32(hyp) + i32(fl) + i32(ce)
  state.sum = s + c + ang + cr.z + dp + dd
  state.ok = abs(hyp - 5.0) < 0.001
    && abs(s) < 0.001
    && abs(c - 1.0) < 0.001
    && abs(ang - 0.785398) < 0.001
    && abs(cr.z - 1.0) < 0.001
    && abs(dp) < 0.001
    && abs(dd - 1.414213) < 0.001
    && state.int_val == 12
}
scenario check_math {
  seed: 42
  ticks: 2
  expect: [ always => state.ok ]
}
"#;
    let game = compile_source(src, Some("math_v02.vsd")).expect("math v0.2 should compile");
    let r1 = verify_game(&game, 0);
    let r2 = verify_game(&game, 0);
    assert_eq!(r1.verdict, "PASS", "math test failed: {:?}", r1);
    assert_eq!(r1.scenarios[0].state_hash, r2.scenarios[0].state_hash);
}

#[test]
fn dsl_v02_dynamic_rotation_and_raycast() {
    let src = r##"
world { title: "RotAndRay" tick_hz: 60 gravity: (0, 0, 0) }
part cube = box(2.0, 2.0, 2.0) | mat("#38bdf8")
prefab spinner_p { mesh: cube, body: kinematic, collider: box, tags: ["target"] }
entity spinner: spinner_p at (0, 1.0, -10.0)

state {
  @hud angle: f32 = 0.0
  @hud hit_ok: bool = false
  @hud miss_ok: bool = false
  @hud rot_ok: bool = false
}

on_tick(dt) {
  state.angle = state.angle + 90.0 * dt
  set_rot(spinner, (0.0, state.angle, 0.0))
  let r = rot(spinner)
  if abs(r.y) > 5.0 {
    state.rot_ok = true
  }

  if let h = raycast((0.0, 1.0, 0.0), (0.0, 0.0, -1.0), 30.0) {
    if h.entity == spinner && h.dist > 8.0 && h.dist < 10.5 && h.normal.z > 0.3 && h.point.z < -8.0 {
      state.hit_ok = true
    }
  }

  if let m = raycast((0.0, 1.0, 0.0), (0.0, 1.0, 0.0), 20.0) {
    state.miss_ok = false
  } else {
    state.miss_ok = true
  }
}

scenario check_rot_and_ray {
  seed: 7
  ticks: 20
  expect: [
    within 20 => state.rot_ok && state.hit_ok && state.miss_ok
  ]
}
"##;
    let game = compile_source(src, Some("rot_ray.vsd")).expect("rot/raycast should compile");
    let r1 = verify_game(&game, 0);
    let r2 = verify_game(&game, 0);
    assert_eq!(r1.verdict, "PASS", "rot/raycast failed: {:?}", r1);
    assert_eq!(r1.scenarios[0].state_hash, r2.scenarios[0].state_hash);
}

#[test]
fn dsl_v02_bounded_lists_and_foreach() {
    let src = r##"
world { title: "ListsV02" tick_hz: 60 gravity: (0, 0, 0) }
part orb = sphere(0.5, segs=8) | mat("#facc15")
prefab orb_p { mesh: orb, body: kinematic, collider: sphere }

state {
  @hud count: list<entity, 4> = []
  nums: list<i32, 4> = []
  @hud total: i32 = 0
  @hud overflow_blocked: bool = false
  @hud passed: bool = false
}

on_init {
  for i in 0..4 {
    let _p = state.nums.push((i + 1) * 10)
    if let e = spawn(orb_p, (f32(i) * 2.0, 1.0, 0.0), (0, 0, 0)) {
      let _q = state.count.push(e)
    }
  }
  // 5th push exceeds capacity 4 -> returns false cleanly
  state.overflow_blocked = !state.nums.push(999)

  // Mutate index 1 (20 -> 25), remove_swap index 0 (10 replaced by 40, len becomes 3)
  state.nums.set(1, 25)
  state.nums.remove_swap(0)

  let sum = 0
  for x in state.nums {
    sum = sum + x
  }
  state.total = sum

  // Iterate entity list and lift every orb by +1 on Y
  for e in state.count {
    let p = pos(e)
    set_pos(e, (p.x, p.y + 1.0, p.z))
  }

  let first_orb = state.count.get(0)
  let lifted = pos(first_orb).y > 1.5
  state.nums.clear()
  state.passed = state.overflow_blocked && state.total == 95 && state.nums.len() == 0 && state.count.len() == 4 && lifted
}

scenario check_lists {
  seed: 9
  ticks: 2
  expect: [ always => state.passed ]
}
"##;
    let game = compile_source(src, Some("lists.vsd")).expect("lists should compile");
    let r1 = verify_game(&game, 0);
    let r2 = verify_game(&game, 0);
    assert_eq!(r1.verdict, "PASS", "lists failed: {:?}", r1);
    assert_eq!(r1.scenarios[0].state_hash, r2.scenarios[0].state_hash);
}

#[test]
fn dsl_v02_list_out_of_bounds_traps_cleanly() {
    let src = r#"
world { title: "BoundsFail" tick_hz: 60 }
state {
  xs: list<i32, 4> = []
  @hud v: i32 = 0
}
on_tick(dt) {
  state.v = state.xs.get(0)
}
scenario check_oob {
  seed: 1
  ticks: 2
  expect: [ always => state.v >= 0 ]
}
"#;
    let game = compile_source(src, Some("oob.vsd")).expect("oob test should compile");
    let rep = verify_game(&game, 0);
    assert_eq!(rep.verdict, "FAIL");
    let err = rep.scenarios[0].error.as_ref().expect("expected bounds failure");
    assert_eq!(err.code, "E_BOUNDS_EXCEEDED");
}

#[test]
fn dsl_v02_rejects_impure_mutations_in_invariants() {
    let src = r#"
world { title: "ImpureInv" tick_hz: 60 }
state { xs: list<i32, 4> = [] }
invariant bad_inv {
  state.xs.push(1)
}
"#;
    let err = compile_source(src, Some("impure.vsd")).expect_err("impure list push in invariant must fail");
    assert_eq!(err[0].code, "E_IMPURE_CONTRACT");
}

#[test]
fn aaa_graphics_and_complex_geometry_end_to_end() {
    let src = r##"
world { title: "AAA_Geom" tick_hz: 60 gravity: (0, -9.81, 0) sky: "night" }

part floor_p = box(20.0, 0.5, 20.0)
  | mat("#182032", roughness=0.4, pattern="asphalt", scale=0.8)

part carved_arch = box(4.0, 4.0, 2.0)
  | cut(box(2.0, 2.5, 3.0) | at(0, -0.5, 0))
  | mat("#1e293b", metallic=0.8, roughness=0.3, pattern="hex", scale=1.0)
  | add(torus(1.0, 0.15, segs=20, tube_segs=8) | at(0, 2.4, 0) | mat("#ec4899", emissive=1.2))

part intersected_prism = box(2.0, 2.0, 2.0)
  | intersect(box(2.0, 2.0, 2.0) | at(1.0, 0.0, 0.0))
  | mat("#38bdf8", metallic=0.6, pattern="grid")

part custom_avatar = extrude([(0.0, -0.8), (0.6, 0.5), (-0.6, 0.5)], 0.3)
  | mat("#e2e8f0", metallic=0.9, pattern="carbon", scale=2.0)
  | add(revolve([(0.2, -0.2), (0.15, 0.2)], segs=12) | at(0, 0.25, 0) | mat("#22d3ee", emissive=1.0))

part cable_arch = tube([(-3.0, 0.0, 0.0), (-2.0, 3.0, 0.0), (2.0, 3.0, 0.0), (3.0, 0.0, 0.0)], 0.2, segs=10)
  | mat("#a855f7", emissive=1.0)

prefab ground_pf { mesh: floor_p, body: static, collider: box }
prefab arch_pf   { mesh: carved_arch, body: decorative, tags: ["deco"] }
prefab cable_pf  { mesh: cable_arch, body: decorative }
prefab prism_pf  { mesh: intersected_prism, body: kinematic, collider: box }

entity ground: ground_pf at (0, -0.25, 0)
entity arch:   arch_pf   at (0, 2.0, -6.0)
entity cable:  cable_pf  at (0, 0.0, -3.0)
entity prism:  prism_pf  at (3.0, 1.0, -5.0)

light neon_spot { at: (0, 4.0, -4.0), color: "#ec4899", intensity: 20.0, radius: 24.0 }

player runner {
  mode: tps
  mesh: custom_avatar
  spawn: (0, 1.0, 0.0)
  speed: 8.0
  jump: 7.0
}

state {
  @hud deco_moved: bool = false
  @hud passed_through_deco: bool = false
}

on_tick(dt) {
  set_rot(arch, (0.0, 45.0, 0.0))
  if abs(rot(arch).y - 45.0) < 0.1 && has_tag(arch, "deco") {
    state.deco_moved = true
  }
  // Decorative entities have NO collider, so raycast straight at arch passes through!
  if let h = raycast((0.0, 2.0, 0.0), (0.0, 0.0, -1.0), 15.0) {
    state.passed_through_deco = false
  } else {
    state.passed_through_deco = true
  }
}

scenario check_aaa {
  seed: 123
  ticks: 10
  expect: [
    within 10 => state.deco_moved && state.passed_through_deco
  ]
}
"##;
    let game = compile_source(src, Some("aaa.vsd")).expect("AAA geometry & visual features must compile");
    assert_eq!(game.lights.len(), 1);
    assert_eq!(
        game.player.as_ref().and_then(|p| p.mesh_part.as_deref()),
        Some("custom_avatar")
    );
    assert_eq!(game.parts["carved_arch"].materials.len(), 2);
    assert!((game.parts["intersected_prism"].volume() - 4.0).abs() < 0.05);
    assert!(game.parts["carved_arch"].is_watertight());
    assert!(game.parts["cable_arch"].is_watertight());

    let r1 = verify_game(&game, 0);
    let r2 = verify_game(&game, 0);
    assert_eq!(r1.verdict, "PASS", "AAA test failed: {:?}", r1);
    assert_eq!(r1.scenarios[0].state_hash, r2.scenarios[0].state_hash);
}

#[test]
fn multifile_imports_match_monolithic_replay_and_vsdpkg_bit_for_bit() {
    use std::collections::BTreeMap;
    use vsdbox_dsl::{compile_file, compile_file_with_deps};

    let tmp = std::env::temp_dir().join(format!(
        "vsdbox_multifile_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("world/geo")).unwrap();
    std::fs::create_dir_all(tmp.join("logic")).unwrap();
    std::fs::create_dir_all(tmp.join("checks")).unwrap();

    // Arbitrary folder/file structure + nested import + diamond import + split `state` blocks
    let shared_src = r##"
fn bonus_points(base: i32) -> i32 {
  base + 25
}
"##;
    let shapes_src = r##"
part floor_m = box(20.0, 0.5, 20.0) | mat("#334155")
part goal_m  = sphere(0.7, segs=14) | mat("#22d3ee", emissive=1.1)
"##;
    let layout_src = r##"
import "geo/shapes.vsd"

prefab floor_p { mesh: floor_m, body: static, collider: box }
prefab goal_p  { mesh: goal_m,  body: kinematic, collider: sphere, trigger: true, tags: ["goal"] }

entity floor: floor_p at (0, -0.25, 0)
entity goal:  goal_p  at (0, 1.0, -5.0)

player hero {
  mode: tps
  spawn: (0, 1.1, 2.0)
  speed: 8.0
  jump: 6.0
}

camera main_cam { at: (0, 6, 10), look: (0, 1, -4), fov: 55 }
"##;
    let rules_src = r##"
import "shared_helpers.vsd"

state {
  @hud status: str = "playing"
  elapsed: f32 = 0.0
}

on_trigger(zone, other) {
  if other == hero && has_tag(zone, "goal") && state.status == "playing" {
    state.score = state.score + bonus_points(75)
    state.status = "won"
  }
}

on_tick(dt) {
  state.elapsed = state.elapsed + dt
}
"##;
    let checks_src = r##"
import "../logic/shared_helpers.vsd"

invariant score_non_neg { state.score >= 0 }

scenario win_run {
  seed: 42
  ticks: 140
  inputs: [ at 0..120 => { move: (0, 0, 1) } ]
  expect: [ within 140 => state.status == "won" && state.score == 100 ]
}
"##;
    let entry_src = r##"
world {
  title: "Multi-File Arena"
  gravity: (0, -18.0, 0)
  tick_hz: 60
  bounds: [-40..40, -10..40, -40..40]
  sky: "sunset"
  seed: 42
  fuel_per_tick: 50000
}

state {
  @hud score: i32 = 0
}

import "world/layout.vsd"
import "logic/rules.vsd"
import "checks/replays.vsd"
"##;

    std::fs::write(tmp.join("logic/shared_helpers.vsd"), shared_src).unwrap();
    std::fs::write(tmp.join("world/geo/shapes.vsd"), shapes_src).unwrap();
    std::fs::write(tmp.join("world/layout.vsd"), layout_src).unwrap();
    std::fs::write(tmp.join("logic/rules.vsd"), rules_src).unwrap();
    std::fs::write(tmp.join("checks/replays.vsd"), checks_src).unwrap();
    let entry_path = tmp.join("entry.vsd");
    std::fs::write(&entry_path, entry_src).unwrap();

    // Equivalent single-file source (exact same declaration order)
    let mono_src = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        r##"
world {
  title: "Multi-File Arena"
  gravity: (0, -18.0, 0)
  tick_hz: 60
  bounds: [-40..40, -10..40, -40..40]
  sky: "sunset"
  seed: 42
  fuel_per_tick: 50000
}

state {
  @hud score: i32 = 0
}
"##,
        shapes_src,
        layout_src.replace("import \"geo/shapes.vsd\"", ""),
        shared_src,
        rules_src.replace("import \"shared_helpers.vsd\"", ""),
        checks_src.replace("import \"../logic/shared_helpers.vsd\"", ""),
    );

    let (multi_game, deps) = compile_file_with_deps(&entry_path).expect("multi-file should compile");
    let mono_game = compile_source(&mono_src, Some("mono.vsd")).expect("mono should compile");

    // All 6 unique files must be tracked for hot-reload (shared_helpers deduplicated across diamond)
    assert_eq!(deps.len(), 6, "expected 6 unique dependency files, got {:?}", deps);

    let rep_multi = verify_game(&multi_game, 0);
    let rep_mono = verify_game(&mono_game, 0);
    assert_eq!(rep_multi.verdict, "PASS", "multi verify failed: {:?}", rep_multi);
    assert_eq!(rep_mono.verdict, "PASS", "mono verify failed: {:?}", rep_mono);
    assert_eq!(
        rep_multi.scenarios[0].state_hash, rep_mono.scenarios[0].state_hash,
        "multi-file replay hash must match monolithic replay bit-for-bit"
    );

    // Packing the multi-file game into a single .vsdpkg cartridge works seamlessly
    assert!(!multi_game.wasm.is_empty());
    let h_multi: BTreeMap<String, String> = rep_multi
        .scenarios
        .iter()
        .map(|s| (s.name.clone(), s.state_hash.clone()))
        .collect();
    let (m_multi, pkg_bytes) = vsdbox_dsl::pkg::pack_vsdpkg(&multi_game, true, h_multi).unwrap();
    assert!(m_multi.verified);
    assert_eq!(m_multi.verdict, "PASS");
    assert_eq!(m_multi.parts_count, mono_game.parts.len());
    assert_eq!(m_multi.entities_count, mono_game.entities.len());

    // Unpacked cartridge runs identically without any source files
    let (_man, unpacked, _glb) = vsdbox_dsl::pkg::unpack_vsdpkg(&pkg_bytes).unwrap();
    let rep_unpacked = verify_game(&unpacked, 0);
    assert_eq!(rep_unpacked.verdict, "PASS");
    assert_eq!(rep_unpacked.scenarios[0].state_hash, rep_multi.scenarios[0].state_hash);

    // Cycle detection test
    let cyc_a = tmp.join("cyc_a.vsd");
    let cyc_b = tmp.join("cyc_b.vsd");
    std::fs::write(&cyc_a, "import \"cyc_b.vsd\"\n").unwrap();
    std::fs::write(&cyc_b, "import \"cyc_a.vsd\"\n").unwrap();
    let cyc_err = compile_file(&cyc_a).expect_err("cyclic import must fail");
    assert!(
        cyc_err.iter().any(|d| d.code == "E_IMPORT_CYCLE"),
        "expected E_IMPORT_CYCLE, got {:?}",
        cyc_err
    );

    // Missing file detection test
    let missing_entry = tmp.join("missing_entry.vsd");
    std::fs::write(&missing_entry, "import \"does/not/exist.vsd\"\n").unwrap();
    let miss_err = compile_file(&missing_entry).expect_err("missing import must fail");
    assert!(
        miss_err.iter().any(|d| d.code == "E_IMPORT_NOT_FOUND"),
        "expected E_IMPORT_NOT_FOUND, got {:?}",
        miss_err
    );

    // Duplicate world detection test
    let dup_w_main = tmp.join("dup_w_main.vsd");
    let dup_w_sub = tmp.join("dup_w_sub.vsd");
    std::fs::write(&dup_w_sub, "world { title: \"Sub\" }\n").unwrap();
    std::fs::write(&dup_w_main, "world { title: \"Main\" }\nimport \"dup_w_sub.vsd\"\n").unwrap();
    let dup_err = compile_file(&dup_w_main).expect_err("duplicate world must fail");
    assert!(
        dup_err.iter().any(|d| d.code == "E_DUPLICATE_WORLD"),
        "expected E_DUPLICATE_WORLD, got {:?}",
        dup_err
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn multifile_semantic_errors_point_to_exact_imported_file_and_line() {
    use vsdbox_dsl::compile_file;

    let tmp = std::env::temp_dir().join(format!(
        "vsdbox_multifile_err_loc_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Case 1: unknown prefab on line 4 of arena.vsd
    std::fs::write(
        tmp.join("arena.vsd"),
        "// line 1\npart floor_m = box(10.0, 0.5, 10.0)\nprefab floor_p { mesh: floor_m, body: static, collider: box }\nentity broken: missing_prefab at (0, 0, 0)\n",
    )
    .unwrap();
    std::fs::write(
        tmp.join("rules.vsd"),
        "// line 1\n// line 2\nstate { @hud score: i32 = 0 }\non_tick(dt) {\n  state.score = ghost_var + 1\n}\n",
    )
    .unwrap();
    let main_path = tmp.join("main.vsd");
    std::fs::write(
        &main_path,
        "world { title: \"ErrLoc\" }\nimport \"arena.vsd\"\nimport \"rules.vsd\"\n",
    )
    .unwrap();

    let diags = compile_file(&main_path).expect_err("should fail with semantic errors");
    let arena_err = diags
        .iter()
        .find(|d| d.code == "E_UNKNOWN_PREFAB")
        .expect("expected E_UNKNOWN_PREFAB");
    assert!(
        arena_err.file.as_deref().unwrap_or("").ends_with("arena.vsd"),
        "expected file ending in arena.vsd, got {:?}",
        arena_err.file
    );
    assert_eq!(arena_err.line, Some(4), "expected line 4 in arena.vsd, got {:?}", arena_err);

    let rules_err = diags
        .iter()
        .find(|d| d.code == "E_UNKNOWN_IDENT")
        .expect("expected E_UNKNOWN_IDENT");
    assert!(
        rules_err.file.as_deref().unwrap_or("").ends_with("rules.vsd"),
        "expected file ending in rules.vsd, got {:?}",
        rules_err.file
    );
    assert_eq!(rules_err.line, Some(5), "expected line 5 in rules.vsd, got {:?}", rules_err);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn groups_scenario_init_and_hud_list_end_to_end() {
    use vsdbox_abi::TelemetryValue;

    let src = r##"
world {
  title: "Levels, Groups & HUD List"
  gravity: (0, -9.81, 0)
  tick_hz: 60
  bounds: [-40..40, -10..40, -40..40]
  sky: "day"
  seed: 42
  fuel_per_tick: 50000
}

part wall_m = box(2.0, 2.0, 2.0) | mat("#38bdf8")
prefab wall_p { mesh: wall_m, body: static, collider: box, tags: ["level_wall"] }

group level_1 {
  entity w1: wall_p at (0.0, 1.0, -5.0)
}

group level_2 {
  entity w2: wall_p at (0.0, 1.0, -10.0)
}

state {
  @hud level: i32 = 1
  @hud scorecard: list<i32, 9> = []
  hit_dist: f32 = 0.0
}

fn load_current_level() {
  unload_groups()
  if state.level == 1 {
    load_group(level_1)
  }
  if state.level == 2 {
    load_group(level_2)
  }
}

on_init {
  load_current_level()
  state.scorecard.push(state.level)
}

on_tick(dt) {
  if let h = raycast((0.0, 1.0, 0.0), (0.0, 0.0, -1.0), 20.0) {
    state.hit_dist = h.dist
  } else {
    state.hit_dist = -1.0
  }
  if state.level == 1 && state.scorecard.len() == 1 {
    state.level = 2
    load_current_level()
    state.scorecard.push(4)
    state.scorecard.push(2)
  }
}

scenario switch_from_level_1 {
  seed: 42
  ticks: 5
  expect: [
    within 5 => state.level == 2 && state.hit_dist > 8.5 && state.hit_dist < 9.5 && state.scorecard.len() == 3
  ]
}

scenario jump_directly_to_level_2 {
  seed: 42
  init: { level: 2 }
  ticks: 2
  expect: [
    within 2 => state.level == 2 && state.hit_dist > 8.5 && state.hit_dist < 9.5 && state.scorecard.len() == 1
  ]
}
"##;

    let game = compile_source(src, Some("groups_hud.vsd")).expect("should compile");
    let r1 = verify_game(&game, 0);
    let r2 = verify_game(&game, 0);
    assert_eq!(r1.verdict, "PASS", "verify failed: {:?}", r1);
    assert_eq!(r1.scenarios.len(), 2);
    assert_eq!(r1.scenarios[0].state_hash, r2.scenarios[0].state_hash);
    assert_eq!(r1.scenarios[1].state_hash, r2.scenarios[1].state_hash);

    // @hud list<i32, 9> must expose its actual elements as TelemetryValue::List
    assert_eq!(
        r1.scenarios[0].hud.get("scorecard"),
        Some(&TelemetryValue::List(vec![
            TelemetryValue::I32(1),
            TelemetryValue::I32(4),
            TelemetryValue::I32(2),
        ]))
    );
    assert_eq!(
        r1.scenarios[1].hud.get("scorecard"),
        Some(&TelemetryValue::List(vec![TelemetryValue::I32(2)]))
    );
}





