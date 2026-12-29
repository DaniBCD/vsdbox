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

#[test]
fn parameterized_parts_prefabs_and_repeat_groups() {
    let src = r##"
world {
    title: "Param & Repeat Arena"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-40..40, -10..40, -40..40]
    sky: "day"
    seed: 42
    fuel_per_tick: 50000
}

part ground_mesh = box(30, 1, 30) | mat("#2e4053")
part crate_mesh(col: color, h: f32) = box(1.0, h, 1.0) | mat(col)

prefab ground {
    mesh: ground_mesh
    body: static
    collider: box
}

prefab crate(col: color, h: f32) {
    mesh: crate_mesh(col, h)
    body: static
    collider: box
    tags: ["crate"]
}

entity floor: ground at (0, -0.5, 0)

// Top-level nested repeat with parameterized prefab calls
repeat x in 0..3 {
    repeat z in 0..2 {
        entity : crate("#ff6b6b", 1.0) at (x * 2.0, 0.5, z * 2.0)
    }
}

// Group using repeat + distinct color/height specialization
group wave_a {
    repeat i in 0..4 {
        entity : crate("#22c55e", 1.5) at (i * 2.0 - 3.0, 0.75, -6.0)
    }
}

state {
    @hud initial_crates: i32 = 0
    @hud wave_crates: i32 = 0
    @hud after_unload: i32 = 0
}

on_init {
    state.initial_crates = count_in_radius((2.0, 0.5, 1.0), 4.5, "crate")
    load_group(wave_a)
    state.wave_crates = count_in_radius((0.0, 0.75, -6.0), 4.5, "crate")
    unload_group(wave_a)
    state.after_unload = count_in_radius((0.0, 0.75, -6.0), 4.5, "crate")
}

scenario check_counts {
    seed: 42
    ticks: 10
    expect: [
        always => state.initial_crates == 6 && state.wave_crates == 4 && state.after_unload == 0
    ]
}
"##;

    let game = vsdbox_dsl::compile_source(src, Some("param_repeat.vsd")).expect("compile");
    // Monomorphization deduplicates identical (col, h) pairs:
    // ground_mesh + crate_mesh("#ff6b6b", 1.0) + crate_mesh("#22c55e", 1.5) = 3 concrete parts
    assert_eq!(game.parts.len(), 3, "expected 3 deduplicated parts, got {:?}", game.parts.keys().collect::<Vec<_>>());
    // Floor + 3*2 top-level crates = 7 static entities
    assert_eq!(game.entities.len(), 7);
    assert_eq!(game.groups.len(), 1);
    assert_eq!(game.groups[0].entities.len(), 4);

    let rep = verify_game(&game, 0);
    assert_eq!(rep.verdict, "PASS", "verify failed: {:?}", rep);
}

#[test]
fn destructible_blocks_explode_and_radius_queries() {
    let src = r##"
world {
    title: "Demolition Lab"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-40..40, -10..40, -40..40]
    sky: "day"
    seed: 42
    fuel_per_tick: 50000
}

part floor_mesh = box(30, 1, 30) | mat("#334155")
part brick_mesh = box(1.0, 1.0, 1.0) | mat("#d97706")
part pillar_mesh = box(1.0, 3.0, 1.0) | mat("#38bdf8")
part barrel_mesh = box(0.8, 0.8, 0.8) | mat("#ef4444")

prefab floor_p {
    mesh: floor_mesh
    body: static
    collider: box
}

prefab brick {
    mesh: brick_mesh
    body: static
    collider: box
    destructible: true
    tags: ["wall"]
}

prefab pillar {
    mesh: pillar_mesh
    body: static
    collider: box
    tags: ["backstop"]
}

prefab barrel {
    mesh: barrel_mesh
    body: dynamic(mass=2.0)
    collider: box
    tags: ["barrel"]
}

entity ground: floor_p at (0, -0.5, 0)
// Wall of 5 destructible bricks along X at z = 0
repeat i in -2..3 {
    entity : brick at (i * 1.1, 0.5, 0.0)
}
// Indestructible pillar directly behind center brick at z = -4
entity back_pillar: pillar at (0.0, 1.5, -4.0)
// Dynamic barrel near blast zone to verify radial impulse
entity dyn_barrel: barrel at (0.0, 0.5, 1.4)

state {
    @hud wall_before: i32 = 0
    @hud found_before: bool = false
    @hud hit_wall_before: bool = false
    @hud destroyed_count: i32 = 0
    @hud wall_after: i32 = 0
    @hud hit_pillar_after: bool = false
    @hud barrel_moved: bool = false
    detonated: bool = false
}

on_tick(dt) {
    if !state.detonated {
        state.detonated = true
        state.wall_before = count_in_radius((0.0, 0.5, 0.0), 1.6, "wall")
        if let e = find_in_radius((0.0, 0.5, 0.0), 1.6, "wall") {
            state.found_before = has_tag(e, "destructible")
        }
        // Ray along -Z right in front of the wall; must hit wall first
        if let h2 = raycast((0.0, 0.5, 0.9), (0.0, 0.0, -1.0), 20.0) {
            state.hit_wall_before = has_tag(h2.entity, "wall")
        }

        // Detonate right at center brick with radius 1.6 -> destroys center + 2 neighbors (3 bricks)
        state.destroyed_count = explode((0.0, 0.5, 0.0), 1.6, 18.0)
        state.wall_after = count_in_radius((0.0, 0.5, 0.0), 1.6, "wall")

        // Immediately cast the exact same ray: center brick collider is gone, so ray reaches back_pillar!
        if let h3 = raycast((0.0, 0.5, 0.9), (0.0, 0.0, -1.0), 20.0) {
            state.hit_pillar_after = has_tag(h3.entity, "backstop")
        }
    }
    let bp = pos(dyn_barrel)
    if bp.z > 1.7 || bp.y > 0.7 {
        state.barrel_moved = true
    }
}

scenario blast_carves_crater {
    seed: 42
    ticks: 30
    expect: [
        within 30 => state.wall_before == 3 && state.found_before && state.hit_wall_before && state.destroyed_count == 3 && state.wall_after == 0 && state.hit_pillar_after && state.barrel_moved
    ]
}
"##;

    let game = vsdbox_dsl::compile_source(src, Some("demolition.vsd")).expect("compile");
    let r1 = verify_game(&game, 0);
    let r2 = verify_game(&game, 0);
    assert_eq!(r1.verdict, "PASS", "verify failed: {:?}", r1);
    assert_eq!(r1.scenarios[0].state_hash, r2.scenarios[0].state_hash);
}

#[test]
fn native_2d_side_scroller_caverns_example() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/09_caverns_2d.vsd");
    let game = vsdbox_dsl::compile_file(&path).expect("09_caverns_2d.vsd should compile");
    assert_eq!(game.world.space, vsdbox_dsl::ir::WorldSpace::TwoD);
    assert_eq!(game.world.sky, "flat");
    assert!(game.cameras.iter().any(|c| c.ortho.is_some() && c.follow.is_some()));

    let r1 = verify_game(&game, 0);
    let r2 = verify_game(&game, 0);
    assert_eq!(r1.verdict, "PASS", "09_caverns_2d verify failed: {:?}", r1);
    assert_eq!(r1.scenarios[0].state_hash, r2.scenarios[0].state_hash);
}

#[test]
fn native_2d_topdown_mode_is_planar_and_deterministic() {
    let src = r##"
world {
    title: "TopDown 2D Lab"
    space: "2d"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-20..20, -20..20, -5..5]
    sky: "flat"
    seed: 7
    fuel_per_tick: 50000
}

part wall_m = rect(20.0, 1.0) | mat("#334155")
part player_m = circle(0.45) | mat("#38bdf8", emissive=0.4)
part crate_m = rect(1.0, 1.0) | mat("#f59e0b")

prefab wall_p { mesh: wall_m, body: static, collider: box }
prefab crate_p { mesh: crate_m, body: dynamic(mass=1.0), collider: box }

entity top_wall: wall_p at (0.0, 8.0, 0.0)
entity bot_wall: wall_p at (0.0, -8.0, 0.0)
entity box_2d: crate_p at (2.0, 0.0, 0.0)

player ship {
    mode: topdown2d
    mesh: player_m
    spawn: (0.0, 0.0, 0.0)
    speed: 6.0
    radius: 0.45
    height: 0.9
}

camera main {
    at: (0.0, 0.0, 20.0)
    look: (0.0, 0.0, 0.0)
    ortho: 12.0
    follow: ship
}

state {
    @hud reached: bool = false
}

invariant planar_z {
    abs(pos(ship).z) < 0.01 && abs(pos(box_2d).z) < 0.01
}

on_tick(dt) {
    let p = pos(ship)
    if p.x > 2.5 && p.y > 2.5 {
        state.reached = true
    }
}

scenario move_xy_topdown {
    seed: 7
    ticks: 60
    inputs: [
        at 0..60 => { move: (1.0, 0.0, 1.0) }
    ]
    expect: [
        within 60 => state.reached,
        always => abs(pos(ship).z) < 0.01 && abs(pos(box_2d).z) < 0.01
    ]
}
"##;

    let game = vsdbox_dsl::compile_source(src, Some("topdown_2d.vsd")).expect("compile");
    let r1 = verify_game(&game, 0);
    let r2 = verify_game(&game, 0);
    assert_eq!(r1.verdict, "PASS", "topdown2d failed: {:?}", r1);
    assert_eq!(r1.scenarios[0].state_hash, r2.scenarios[0].state_hash);
}

#[test]
fn aaa_emerald_valley_showcase_verifies_deterministically() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/10_emerald_valley_aaa.vsd");
    let game = vsdbox_dsl::compile_file(&path).expect("10_emerald_valley_aaa.vsd should compile");

    let terrain = game
        .parts
        .get("valley_terrain")
        .expect("valley_terrain part should exist");
    assert!(terrain.triangles.len() > 2000);
    assert!((terrain.smooth_angle_deg - 68.0).abs() < 1e-3);
    assert!(terrain.compute_vertex_normals().len() == terrain.triangles.len() * 3);

    let r1 = verify_game(&game, 0);
    let r2 = verify_game(&game, 0);
    assert_eq!(r1.verdict, "PASS", "10_emerald_valley_aaa verify failed: {:?}", r1);
    assert_eq!(r1.scenarios[0].state_hash, r2.scenarios[0].state_hash);
}

#[test]
fn vfx_and_camera_shake_are_visual_only_and_preserve_state_hash() {
    let base_src = r##"
world {
    title: "VFX Determinism"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-20..20, -10..20, -20..20]
    sky: "sunset"
    seed: 9
    fuel_per_tick: 50000
}

part floor_m = terrain(16.0, 16.0, seed=5, amp=0.8, freq=0.1, segs=10) | smooth(60.0) | mat("#447744", pattern="grass")
part ball_m = sphere(0.5, segs=12) | smooth(70.0) | mat("#ff5522", clearcoat=1.0, pattern="marble")

prefab floor_p { mesh: floor_m, body: static, collider: auto }
prefab ball_p { mesh: ball_m, body: dynamic(mass=2.0), collider: sphere }

entity ground: floor_p at (0.0, -1.0, 0.0)
entity orb: ball_p at (0.0, 3.0, 0.0)

state {
    @hud ticks: i32 = 0
}

on_tick(dt) {
    state.ticks = state.ticks + 1
    __VFX_HOOK__
}

scenario drop_test {
    seed: 9
    ticks: 30
    inputs: []
    expect: [ within 30 => state.ticks == 30 ]
}
"##;

    let src_plain = base_src.replace("__VFX_HOOK__", "");
    let src_vfx = base_src.replace(
        "__VFX_HOOK__",
        "if state.ticks == 10 { vfx(\"explosion\", pos(orb), \"#ff8822\", 1.5)\n vfx(\"ring\", pos(orb), \"#38e8ff\", 1.2)\n camera_shake(0.6, 0.3) }",
    );

    let g_plain = vsdbox_dsl::compile_source(&src_plain, Some("plain.vsd")).expect("compile plain");
    let g_vfx = vsdbox_dsl::compile_source(&src_vfx, Some("vfx.vsd")).expect("compile vfx");

    let r_plain = verify_game(&g_plain, 0);
    let r_vfx = verify_game(&g_vfx, 0);
    assert_eq!(r_plain.verdict, "PASS");
    assert_eq!(r_vfx.verdict, "PASS");
    // Visual VFX & camera shake must NEVER perturb deterministic physics or state_hash!
    assert_eq!(r_plain.scenarios[0].state_hash, r_vfx.scenarios[0].state_hash);

    // LiveSession must emit both VFX and Shake events at tick 10
    let mut sess = vsdbox_sim::LiveSession::new(&g_vfx, 9).expect("live session");
    let mut total_vfx = 0usize;
    let mut got_shake = false;
    for _ in 0..12 {
        sess.step(&vsdbox_abi::InputFrame::default()).expect("step");
        let (vfxs, sh) = sess.drain_vfx_and_shake();
        total_vfx += vfxs.len();
        if sh.is_some() {
            got_shake = true;
        }
    }
    assert_eq!(total_vfx, 2, "expected 2 VFX events from tick 10");
    assert!(got_shake, "expected camera_shake event from tick 10");
    assert_eq!(sess.snapshot().vfx.len(), 2, "snapshot should expose active VFX for CPU renderer");
}

#[test]
fn game_feel_and_sfx_preserve_determinism_and_clip_snapshots() {
    let base_src = r##"
world {
    title: "Game Feel & SFX Determinism"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-20..20, -10..20, -20..20]
    sky: "day"
    seed: 12
    fuel_per_tick: 50000
}

part floor_m = box(20.0, 1.0, 20.0) | mat("#446688")
part gem_m = sphere(0.45, segs=12) | mat("#38e8ff", emissive=1.1)

prefab floor_p { mesh: floor_m, body: static, collider: box }
prefab gem_p { mesh: gem_m, body: dynamic(mass=1.0), collider: sphere __PREFAB_FX__ }

entity ground: floor_p at (0.0, -0.5, 0.0)
entity gem: gem_p at (0.0, 4.0, 0.0)

state {
    @hud ticks: i32 = 0
}

on_tick(dt) {
    state.ticks = state.ticks + 1
    __FX_HOOK__
}

scenario drop_gem {
    seed: 12
    ticks: 30
    inputs: []
    expect: [ within 30 => state.ticks == 30 ]
}
"##;

    let src_plain = base_src
        .replace("__PREFAB_FX__", "")
        .replace("__FX_HOOK__", "");
    let src_fx = base_src
        .replace("__PREFAB_FX__", ", anim: spin_bob(120.0, 0.2, 2.0), trail: \"#38e8ff\"")
        .replace(
            "__FX_HOOK__",
            "if state.ticks == 10 { floating_text(\"+100\", pos(gem), \"#ffd166\")\n hitstop(40.0)\n sfx(\"pickup\", 1.2, 0.8) }",
        );

    let g_plain = vsdbox_dsl::compile_source(&src_plain, Some("plain_gf.vsd")).expect("compile plain");
    let g_fx = vsdbox_dsl::compile_source(&src_fx, Some("fx_gf.vsd")).expect("compile fx");

    let r_plain = verify_game(&g_plain, 0);
    let r_fx = verify_game(&g_fx, 0);
    assert_eq!(r_plain.verdict, "PASS");
    assert_eq!(r_fx.verdict, "PASS");
    // Declarative anim, trails, floating_text, hitstop, and sfx must NEVER affect physics or state_hash!
    assert_eq!(r_plain.scenarios[0].state_hash, r_fx.scenarios[0].state_hash);

    // Verify LiveSession drains all presentation events cleanly
    let mut sess = vsdbox_sim::LiveSession::new(&g_fx, 12).expect("live session");
    let mut texts = 0usize;
    let mut max_hs = 0.0f32;
    let mut sfxs = 0usize;
    for _ in 0..14 {
        sess.step(&vsdbox_abi::InputFrame::default()).expect("step");
        let (_v, _sh, fts, hs, ss) = sess.drain_fx_events();
        texts += fts.len();
        max_hs = max_hs.max(hs);
        sfxs += ss.len();
    }
    assert_eq!(texts, 1, "expected 1 floating_text event");
    assert!((max_hs - 40.0).abs() < 1e-3, "expected 40ms hitstop");
    assert_eq!(sfxs, 1, "expected 1 sfx event");

    let snap = sess.snapshot();
    assert_eq!(snap.floating_texts.len(), 1);
    assert!(!snap.trails.is_empty(), "moving entity with trail should record trail breadcrumbs");

    // Verify single-pass clip snapshot helper produces expected frame count
    let clip_snaps =
        vsdbox_sim::simulate_clip_snapshots(&g_fx, Some("drop_gem"), 0, 30, 6).expect("clip snaps");
    assert_eq!(clip_snaps.len(), 6); // ticks 0, 6, 12, 18, 24, 30
}

#[test]
fn import_glb_end_to_end_compiles_verifies_and_packages() {
    let dir = std::env::temp_dir().join(format!("vsdbox_glb_import_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");

    // Export a valid multi-material GLB mesh to disk
    let mut prop = vsdbox_geom::GeomMesh::make_capsule(0.35, 1.2, 14);
    prop.apply_material(vsdbox_geom::Material {
        color: [0.15, 0.78, 0.92],
        metallic: 0.7,
        roughness: 0.25,
        ..Default::default()
    });
    let glb_bytes = vsdbox_geom::export_scene_glb(&[("statue", &prop)]);
    let glb_path = dir.join("statue.glb");
    std::fs::write(&glb_path, &glb_bytes).expect("write glb");

    let vsd_path = dir.join("main.vsd");
    let vsd_src = r##"
world {
    title: "GLB Import Test"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-20..20, -10..20, -20..20]
    sky: "day"
    seed: 5
    fuel_per_tick: 50000
}

part floor_m = rounded_box(16.0, 1.0, 16.0, 0.12, 2) | mat("#3a4b5c")
part imported_statue = import_glb("statue.glb") | scale(1.1)

prefab floor_p { mesh: floor_m, body: static, collider: box }
prefab statue_p { mesh: imported_statue, body: dynamic(mass=5.0), collider: capsule }

entity floor: floor_p at (0.0, -0.5, 0.0)
entity statue: statue_p at (0.0, 2.0, 0.0)

scenario settle {
    seed: 5
    ticks: 60
    inputs: []
    expect: [ within 60 => pos(statue).y > 0.2 && pos(statue).y < 1.2 ]
}
"##;
    std::fs::write(&vsd_path, vsd_src).expect("write vsd");

    let (game, deps) = vsdbox_dsl::compile_file_with_deps(&vsd_path).expect("compile_file_with_deps");
    assert!(
        deps.iter().any(|p| p.file_name().and_then(|n| n.to_str()) == Some("statue.glb")),
        "expected statue.glb to be tracked in hot-reload deps: {:?}",
        deps
    );
    let statue_part = game.parts.get("imported_statue").expect("imported_statue part");
    assert!(statue_part.triangles.len() >= 100);
    assert!(statue_part.is_watertight());

    let rep = verify_game(&game, 0);
    assert_eq!(rep.verdict, "PASS", "verify failed: {:?}", rep);

    // Pack and unpack .vsdpkg to prove imported GLB geometry is self-contained inside the package
    let (_pack_manifest, pkg_bytes) =
        vsdbox_dsl::pkg::pack_vsdpkg(&game, true, std::collections::BTreeMap::new()).expect("pack");
    let (_manifest, unpacked, _scene_glb) =
        vsdbox_dsl::pkg::unpack_vsdpkg(&pkg_bytes).expect("unpack");
    let rep2 = verify_game(&unpacked, 0);
    assert_eq!(rep2.verdict, "PASS");
    assert_eq!(rep.scenarios[0].state_hash, rep2.scenarios[0].state_hash);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn articulated_rig_play_anim_and_healthbar_are_visual_only() {
    let base_src = r##"
world {
    title: "Rig & Healthbar Determinism"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-20..20, -10..20, -20..20]
    sky: "day"
    seed: 9
    fuel_per_tick: 50000
}

part floor_m = box(20.0, 1.0, 20.0) | mat("#334455")
prefab floor_p { mesh: floor_m, body: static, collider: box }
prefab knight_p {
    rig: character("knight", primary="#c0c8d4", secondary="#2a2f3a", accent="#ff6b35", weapon="sword", pack="cape")
    body: dynamic(mass=70.0)
    collider: capsule
}

entity floor: floor_p at (0.0, -0.5, 0.0)
entity npc: knight_p at (0.0, 1.2, 0.0)

state {
    @hud ticks: i32 = 0
}

on_tick(dt) {
    state.ticks = state.ticks + 1
    move_towards(npc, (4.0, 1.2, -3.0), 3.0)
    __VIS_HOOK__
}

scenario walk {
    seed: 9
    ticks: 40
    inputs: []
    expect: [ within 40 => pos(npc).x > 0.8 ]
}
"##;

    let src_plain = base_src.replace("__VIS_HOOK__", "");
    let src_vis = base_src.replace(
        "__VIS_HOOK__",
        "if state.ticks == 10 { play_anim(npc, \"slash\")\n set_healthbar(npc, 65.0, 100.0, \"#22c55e\") }",
    );

    let g_plain = vsdbox_dsl::compile_source(&src_plain, Some("rig_plain.vsd")).expect("compile plain");
    let g_vis = vsdbox_dsl::compile_source(&src_vis, Some("rig_vis.vsd")).expect("compile vis");
    assert!(!g_vis.rigs.is_empty(), "expected CharacterRig to be registered in CompiledGame.rigs");

    let r_plain = verify_game(&g_plain, 0);
    let r_vis = verify_game(&g_vis, 0);
    assert_eq!(r_plain.verdict, "PASS");
    assert_eq!(r_vis.verdict, "PASS");
    assert_eq!(
        r_plain.scenarios[0].state_hash, r_vis.scenarios[0].state_hash,
        "play_anim and set_healthbar must never alter physics or state_hash"
    );

    let mut sess = vsdbox_sim::LiveSession::new(&g_vis, 9).expect("session");
    for _ in 0..14 {
        sess.step(&vsdbox_abi::InputFrame::default()).expect("step");
    }
    let snap = sess.snapshot();
    let npc_snap = snap
        .entities
        .iter()
        .find(|e| e.rig_name.is_some())
        .expect("rigged npc snapshot");
    assert_eq!(
        npc_snap.active_anim.as_ref().map(|(k, _)| k.as_str()),
        Some("slash")
    );
    assert_eq!(snap.healthbars.len(), 1);
    assert!((snap.healthbars[0].cur - 65.0).abs() < 1e-3);
}

#[test]
fn deterministic_npc_ai_has_los_move_towards_and_steer_avoid() {
    let src = r##"
world {
    title: "NPC AI Verification"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-25..25, -10..25, -25..25]
    sky: "studio"
    seed: 21
    fuel_per_tick: 50000
}

part floor_m = box(30.0, 1.0, 30.0) | mat("#334155")
part pillar_m = box(2.4, 3.0, 2.4) | mat("#94a3b8")

prefab floor_p { mesh: floor_m, body: static, collider: box }
prefab pillar_p { mesh: pillar_m, body: static, collider: box }
prefab bot_p {
    rig: character("cyber", primary="#38bdf8", secondary="#0f172a", accent="#f43f5e", weapon="rifle")
    body: dynamic(mass=65.0)
    collider: capsule
}

entity floor: floor_p at (0.0, -0.5, 0.0)
// Solid pillar directly between bot_a (0, 1.2, 6) and goal (0, 1.2, -6)
entity center_pillar: pillar_p at (0.0, 1.5, 0.0)
entity bot_a: bot_p at (0.0, 1.2, 6.0)
entity bot_b: bot_p at (6.0, 1.2, 6.0)

state {
    @hud los_blocked: bool = true
    @hud los_clear: bool = false
}

on_init {
    state.los_blocked = has_los((0.0, 1.2, 6.0), (0.0, 1.2, -6.0))
    state.los_clear = has_los((6.0, 1.2, 6.0), (6.0, 1.2, -6.0))
}

on_tick(dt) {
    // bot_a must steer around the central pillar to reach z = -6
    steer_avoid(bot_a, (0.0, 1.2, -6.0), 4.5, 2.6)
    // bot_b has clear path and moves directly
    move_towards(bot_b, (6.0, 1.2, -6.0), 4.5)
}

scenario ai_navigation {
    seed: 21
    ticks: 240
    inputs: []
    expect: [
        always => !state.los_blocked && state.los_clear,
        within 240 => pos(bot_a).z < -4.2 && pos(bot_b).z < -5.2
    ]
}
"##;

    let game = vsdbox_dsl::compile_source(src, Some("npc_ai.vsd")).expect("compile npc_ai");
    let r1 = verify_game(&game, 0);
    let r2 = verify_game(&game, 0);
    assert_eq!(r1.verdict, "PASS", "NPC AI scenario failed: {:?}", r1);
    assert_eq!(
        r1.scenarios[0].state_hash, r2.scenarios[0].state_hash,
        "NPC AI steering must be bit-identical across runs"
    );
}

#[test]
fn png_sprite_and_texture_compile_deps_and_package_roundtrip() {
    let tmp = std::env::temp_dir().join(format!(
        "vsdbox_png_sprite_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("mkdir");

    // Create a 16x16 RGBA PNG: transparent outer border, bright cyan opaque center
    let mut rgba = vec![0u8; 16 * 16 * 4];
    for y in 4..12 {
        for x in 4..12 {
            let i = (y * 16 + x) * 4;
            rgba[i] = 40;
            rgba[i + 1] = 220;
            rgba[i + 2] = 255;
            rgba[i + 3] = 255;
        }
    }
    let tex = vsdbox_geom::texture::TextureAsset {
        width: 16,
        height: 16,
        rgba,
    };
    let png_path = tmp.join("hero.png");
    std::fs::write(&png_path, tex.to_png_bytes().expect("encode png")).expect("write png");

    let vsd_src = r##"
world {
    title: "PNG Sprite Test"
    space: "2d"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-20..20, -20..20, -5..5]
    sky: "flat"
    seed: 11
    fuel_per_tick: 50000
}

part hero_sprite = sprite("hero.png", 1.4, 1.4)
part sign_board = box(2.0, 2.0, 0.2) | mat("#ffffff", texture="hero.png")

prefab sign_p { mesh: sign_board, body: static, collider: box }
prefab hero_p { mesh: hero_sprite, body: decorative }

entity sign: sign_p at (0.0, 1.0, 0.0)
entity badge: hero_p at (2.5, 1.0, 0.0)

camera main { at: (0.0, 1.0, 12.0), look: (0.0, 1.0, 0.0), ortho: 6.0 }

state {
    @hud ok: bool = true
}

scenario smoke {
    seed: 11
    ticks: 10
    inputs: []
    expect: [ within 10 => state.ok ]
}
"##;
    let vsd_path = tmp.join("main.vsd");
    std::fs::write(&vsd_path, vsd_src).expect("write vsd");

    let (game, deps) = vsdbox_dsl::compile_file_with_deps(&vsd_path).expect("compile sprite game");
    // Deduplicated to a single embedded PNG asset, and tracked in watch dependencies
    assert_eq!(game.textures.len(), 1);
    assert_eq!(game.textures[0].width, 16);
    assert!(
        deps.iter().any(|p| p.file_name().and_then(|n| n.to_str()) == Some("hero.png")),
        "expected hero.png in asset_deps: {:?}",
        deps
    );

    let rep = verify_game(&game, 0);
    assert_eq!(rep.verdict, "PASS", "sprite game failed: {:?}", rep);

    // Pack and unpack .vsdpkg cartridge and verify embedded PNG survives intact
    let (_m_pack, pkg_bytes) =
        vsdbox_dsl::pkg::pack_vsdpkg(&game, true, std::collections::BTreeMap::new()).expect("pack");
    let (_manifest, unpacked, _glb) = vsdbox_dsl::pkg::unpack_vsdpkg(&pkg_bytes).expect("unpack");
    assert_eq!(unpacked.textures.len(), 1);
    assert_eq!(unpacked.textures[0].rgba, game.textures[0].rgba);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn moving_kinematic_platform_carries_player_and_box_deterministically() {
    let src = r##"
world {
    title: "Moving Platform Carry"
    gravity: (0, -18.0, 0)
    tick_hz: 60
    bounds: [-40..40, -10..40, -40..40]
    sky: "day"
    seed: 33
    fuel_per_tick: 50000
}

part plat_m = box(6.0, 0.6, 6.0) | mat("#38bdf8")
part crate_m = box(1.0, 1.0, 1.0) | mat("#f59e0b")

prefab plat_p { mesh: plat_m, body: kinematic, collider: box, friction: 0.9 }
prefab crate_p { mesh: crate_m, body: dynamic(mass=10.0), collider: box, friction: 0.9 }

entity elevator: plat_p at (0.0, 0.0, 0.0)
entity cargo: crate_p at (1.5, 0.85, 0.0)

player rider {
    mode: tps
    spawn: (-1.0, 1.25, 0.0)
    speed: 6.0
    jump: 7.0
    height: 1.8
    radius: 0.35
}

state {
    @hud t: f32 = 0.0
}

on_tick(dt) {
    state.t = state.t + dt
    let px = state.t * 3.0
    let py = state.t * 0.8
    set_pos(elevator, (px, py, 0.0))
}

scenario ride_elevator {
    seed: 33
    ticks: 120
    inputs: []
    expect: [
        // After 2.0 seconds elevator is at x = 6.0, y = 1.6 -> both rider and cargo must ride along!
        within 120 => pos(rider).x > 4.2 && pos(cargo).x > 6.5 && pos(rider).y > 2.0 && pos(cargo).y > 1.9
    ]
}
"##;

    let game = vsdbox_dsl::compile_source(src, Some("platform_carry.vsd")).expect("compile");
    let r1 = verify_game(&game, 0);
    let r2 = verify_game(&game, 0);
    assert_eq!(r1.verdict, "PASS", "moving platform carry failed: {:?}", r1);
    assert_eq!(r1.scenarios[0].state_hash, r2.scenarios[0].state_hash);
}

#[test]
fn dynamic_sky_weather_music_dialogue_toast_are_visual_only() {
    let base_src = r##"
world {
    title: "Atmosphere & Comms Determinism"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-20..20, -10..20, -20..20]
    sky: "day"
    weather: "snow"
    seed: 55
    fuel_per_tick: 50000
}

part floor_m = box(20.0, 1.0, 20.0) | mat("#334155")
part box_m = box(1.0, 1.0, 1.0) | mat("#22d3ee")

prefab floor_p { mesh: floor_m, body: static, collider: box }
prefab box_p { mesh: box_m, body: dynamic(mass=5.0), collider: box }

entity floor: floor_p at (0.0, -0.5, 0.0)
entity cube: box_p at (0.0, 3.0, 0.0)

camera cam {
    at: (0.0, 4.0, 10.0)
    look: (0.0, 1.0, 0.0)
    follow: cube
    offset: (0.0, 3.5, 8.0)
    smooth: 8.0
}

state {
    @hud ticks: i32 = 0
}

on_tick(dt) {
    state.ticks = state.ticks + 1
    __HOOK__
}

scenario smoke {
    seed: 55
    ticks: 25
    inputs: []
    expect: [ within 25 => state.ticks == 25 ]
}
"##;

    let src_plain = base_src.replace("__HOOK__", "");
    let src_rich = base_src.replace(
        "__HOOK__",
        "if state.ticks == 5 { set_sky(\"night\")\n set_weather(\"rain\")\n music(\"synthwave\", 0.42)\n dialogue(\"GUIDE\", \"Storm incoming!\", 3.0)\n toast(\"WEATHER CHANGED\", 2.0) }",
    );

    let g_plain = vsdbox_dsl::compile_source(&src_plain, Some("plain_atmo.vsd")).expect("plain");
    let g_rich = vsdbox_dsl::compile_source(&src_rich, Some("rich_atmo.vsd")).expect("rich");
    assert_eq!(g_rich.world.weather, "snow");
    assert_eq!(g_rich.cameras[0].smooth, Some(8.0));

    let r_plain = verify_game(&g_plain, 0);
    let r_rich = verify_game(&g_rich, 0);
    assert_eq!(r_plain.verdict, "PASS");
    assert_eq!(r_rich.verdict, "PASS");
    assert_eq!(
        r_plain.scenarios[0].state_hash, r_rich.scenarios[0].state_hash,
        "set_sky, set_weather, music, dialogue, toast must never alter state_hash"
    );

    let mut sess = vsdbox_sim::LiveSession::new(&g_rich, 55).expect("live session");
    let mut got_music = None;
    for _ in 0..8 {
        sess.step(&vsdbox_abi::InputFrame::default()).expect("step");
        if let Some(m) = sess.drain_music_event() {
            got_music = Some(m);
        }
    }
    let snap = sess.snapshot();
    assert_eq!(snap.sky, "night");
    assert_eq!(snap.weather, "rain");
    assert_eq!(
        snap.dialogue.as_ref().map(|d| (d.speaker.as_str(), d.text.as_str())),
        Some(("GUIDE", "Storm incoming!"))
    );
    assert_eq!(snap.toast.as_ref().map(|t| t.text.as_str()), Some("WEATHER CHANGED"));
    assert_eq!(got_music.as_ref().map(|m| m.track.as_str()), Some("synthwave"));
}

#[test]
fn glb_import_preserves_normals_uvs_and_embedded_png_in_vsdpkg() {
    let tmp = std::env::temp_dir().join(format!(
        "vsdbox_glb_tex_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("mkdir");

    let tex = vsdbox_geom::texture::TextureAsset {
        width: 4,
        height: 4,
        rgba: (0..16)
            .flat_map(|i| {
                if (i / 4 + i % 4) % 2 == 0 {
                    [20u8, 200, 255, 255]
                } else {
                    [255u8, 120, 30, 255]
                }
            })
            .collect(),
    };
    let png_bytes = tex.to_png_bytes().expect("encode png");

    // Build a watertight closed textured cube GLB with authored NORMAL + TEXCOORD_0 + embedded PNG
    let faces: [([[f32; 3]; 4], [f32; 3]); 6] = [
        // +Z front
        ([[-1.0, -1.0, 1.0], [1.0, -1.0, 1.0], [1.0, 1.0, 1.0], [-1.0, 1.0, 1.0]], [0.0, 0.0, 1.0]),
        // -Z back
        ([[1.0, -1.0, -1.0], [-1.0, -1.0, -1.0], [-1.0, 1.0, -1.0], [1.0, 1.0, -1.0]], [0.0, 0.0, -1.0]),
        // +X right
        ([[1.0, -1.0, 1.0], [1.0, -1.0, -1.0], [1.0, 1.0, -1.0], [1.0, 1.0, 1.0]], [1.0, 0.0, 0.0]),
        // -X left
        ([[-1.0, -1.0, -1.0], [-1.0, -1.0, 1.0], [-1.0, 1.0, 1.0], [-1.0, 1.0, -1.0]], [-1.0, 0.0, 0.0]),
        // +Y top
        ([[-1.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, -1.0], [-1.0, 1.0, -1.0]], [0.0, 1.0, 0.0]),
        // -Y bottom
        ([[-1.0, -1.0, -1.0], [1.0, -1.0, -1.0], [1.0, -1.0, 1.0], [-1.0, -1.0, 1.0]], [0.0, -1.0, 0.0]),
    ];
    let mut bin = Vec::new();
    for (quad, _) in faces {
        for p in quad {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
    }
    let pos_len = bin.len();
    let norm_off = bin.len();
    for (_, n) in faces {
        for _ in 0..4 {
            for c in n {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
    }
    let norm_len = bin.len() - norm_off;
    let uv_off = bin.len();
    for _ in 0..6 {
        for uv in [[0.0f32, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]] {
            for c in uv {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
    }
    let uv_len = bin.len() - uv_off;
    let idx_off = bin.len();
    for f in 0u16..6 {
        let b = f * 4;
        for i in [b, b + 1, b + 2, b, b + 2, b + 3] {
            bin.extend_from_slice(&i.to_le_bytes());
        }
    }
    let idx_len = bin.len() - idx_off;
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let img_off = bin.len();
    bin.extend_from_slice(&png_bytes);
    let img_len = png_bytes.len();
    while bin.len() % 4 != 0 {
        bin.push(0);
    }

    let json_str = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":24,"type":"VEC3"}},{{"bufferView":1,"componentType":5126,"count":24,"type":"VEC3"}},{{"bufferView":2,"componentType":5126,"count":24,"type":"VEC2"}},{{"bufferView":3,"componentType":5123,"count":36,"type":"SCALAR"}}],"images":[{{"bufferView":4,"mimeType":"image/png"}}],"textures":[{{"source":0}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1.0,1.0,1.0,1.0],"baseColorTexture":{{"index":0}},"metallicFactor":0.0,"roughnessFactor":0.6}}}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2}},"indices":3,"material":0}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
        bin.len(),
        pos_len,
        norm_off,
        norm_len,
        uv_off,
        uv_len,
        idx_off,
        idx_len,
        img_off,
        img_len,
    );
    let mut json_bytes = json_str.into_bytes();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total_len);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total_len as u32).to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E4942u32.to_le_bytes());
    glb.extend_from_slice(&bin);
    std::fs::write(tmp.join("panel.glb"), &glb).expect("write glb");

    let vsd_src = r##"
world {
    title: "GLB Textured Prop"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-20..20, -10..20, -20..20]
    sky: "studio"
    seed: 19
    fuel_per_tick: 50000
}

part panel = import_glb("panel.glb")
prefab panel_p { mesh: panel, body: decorative }
entity prop: panel_p at (0.0, 1.0, 0.0)

camera main { at: (0.0, 1.0, 5.0), look: (0.0, 1.0, 0.0), fov: 50 }

state { @hud ok: bool = true }
scenario smoke { seed: 19, ticks: 5, expect: [ within 5 => state.ok ] }
"##;
    let vsd_path = tmp.join("main.vsd");
    std::fs::write(&vsd_path, vsd_src).expect("write vsd");

    let (game, deps) = vsdbox_dsl::compile_file_with_deps(&vsd_path).expect("compile");
    assert!(deps.iter().any(|p| p.file_name().and_then(|n| n.to_str()) == Some("panel.glb")));
    assert_eq!(game.textures.len(), 1);
    let mesh = game.parts.get("panel").expect("panel part");
    assert_eq!(mesh.normals.len(), 24);
    assert_eq!(mesh.uvs.len(), 24);
    assert_eq!(mesh.materials[0].texture_id, Some(0));

    let rep = verify_game(&game, 0);
    assert_eq!(rep.verdict, "PASS");

    let (_m, pkg_bytes) =
        vsdbox_dsl::pkg::pack_vsdpkg(&game, true, std::collections::BTreeMap::new()).expect("pack");
    let (_manifest, unpacked, _glb) = vsdbox_dsl::pkg::unpack_vsdpkg(&pkg_bytes).expect("unpack");
    assert_eq!(unpacked.textures.len(), 1);
    let up_mesh = unpacked.parts.get("panel").expect("unpacked panel");
    assert_eq!(up_mesh.normals.len(), 24);
    assert_eq!(up_mesh.uvs.len(), 24);
    assert_eq!(up_mesh.materials[0].texture_id, Some(0));

    let _ = std::fs::remove_dir_all(&tmp);
}





const AXES_WORLD: &str = r#"
world { tick_hz: 60 }
state { x: f32 = 0.0, z: f32 = 0.0, yaw: f32 = 0.0, pitch: f32 = 0.0 }
part hero_mesh = capsule(0.35, 1.2)
part floor_mesh = box(60.0, 1.0, 60.0)
prefab hero { mesh: hero_mesh, body: dynamic(mass=1.0), collider: capsule }
prefab floor { mesh: floor_mesh, body: static, collider: box }
entity ground: floor at (0.0, -0.5, 0.0)
entity me: hero at (0.0, 1.0, 0.0)
player me { mode: fps entity: me speed: 5.0 jump: 6.0 }
"#;

#[test]
fn user_functions_take_and_return_vec3() {
    let src = format!(
        r#"{AXES_WORLD}
fn height(v: vec3) -> f32 {{ v.y }}
fn add(a: vec3, b: vec3) -> vec3
  ensures result.x == a.x + b.x
{{ a + b }}
fn mixed(k: f32, v: vec3, n: i32) -> vec3 {{ v * k }}
fn pick(first: bool, a: vec3) -> vec3 {{ if first {{ add(a, a) }} else {{ a }} }}
on_tick(dt) {{
  let s = add((1.0, 2.0, 3.0), (10.0, 20.0, 30.0))
  state.x = height(s)
  state.z = pick(true, mixed(2.0, s, 7)).z
}}
scenario s {{
  ticks: 3
  expect: [ always => state.x == 22.0, always => state.z == 132.0 ]
}}
"#
    );
    let game = vsdbox_dsl::compile_source(&src, Some("fnvec.vsd")).expect("compile");
    let r = verify_game(&game, 0);
    assert_eq!(r.verdict, "PASS", "{:?}", r);
}

#[test]
fn input_look_fields_and_move_axes_follow_the_documented_convention() {
    let world = AXES_WORLD.replace("yaw: f32 = 0.0, pitch: f32 = 0.0", "@hud yaw: f32 = 0.0, @hud pitch: f32 = 0.0");
    let src = format!(
        r#"{world}
on_input(inp) {{
  state.yaw = inp.look_yaw
  state.pitch = inp.look_pitch
}}
on_tick(dt) {{
  state.x = pos(me).x
  state.z = pos(me).z
}}
scenario forward {{
  ticks: 60
  inputs: [ at 0..60 => {{ move: (0, 0, 1) }} ]
  expect: [ within 60 => state.z < -2.0 ]
}}
"#
    );
    let game = vsdbox_dsl::compile_source(&src, Some("axes.vsd")).expect("compile");
    let r = verify_game(&game, 0);
    assert_eq!(r.verdict, "PASS", "{:?}", r);

    let mut sess = vsdbox_sim::LiveSession::new(&game, 1).expect("live session");
    let frame = vsdbox_abi::InputFrame { look_yaw: 0.5, look_pitch: -0.25, ..Default::default() };
    for _ in 0..2 {
        sess.step(&frame).expect("step");
    }
    let hud = format!("{:?}", sess.snapshot().hud);
    assert!(hud.contains("0.5") && hud.contains("-0.25"), "{hud}");
}

#[test]
fn inp_look_is_rejected_with_a_hint() {
    let src = format!("{AXES_WORLD}\non_input(inp) {{ let a = inp.look }}\n");
    let err = vsdbox_dsl::compile_source(&src, Some("look.vsd")).err().expect("must fail");
    assert!(format!("{err:?}").contains("look_yaw"), "{err:?}");
}

fn skeletal_source(on_tick: &str) -> String {
    format!(
        r#"
world {{ tick_hz: 60 }}
state {{ t: i32 = 0 }}
part body = import_glb("bender.glb") | scale(2.0) | at(1.0, 0.0, 0.0)
part floor_mesh = box(20.0, 1.0, 20.0)
prefab hero {{ mesh: body, body: static, collider: box }}
prefab floor {{ mesh: floor_mesh, body: static, collider: box }}
entity ground: floor at (0.0, -0.5, 0.0)
entity me: hero at (0.0, 0.0, 0.0)
on_tick(dt) {{ state.t = state.t + 1
{on_tick}
}}
scenario s {{ ticks: 120 expect: [ always => state.t >= 0 ] }}
"#
    )
}

fn compile_skeletal(on_tick: &str) -> vsdbox_dsl::ir::CompiledGame {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let tag = if on_tick.is_empty() { "plain" } else { "anim" };
    let file = dir.join(format!("fixtures/.skel_{}_{:?}.vsd", tag, std::thread::current().id()));
    std::fs::write(&file, skeletal_source(on_tick)).expect("write source");
    let game = vsdbox_dsl::compile_file(&file);
    std::fs::remove_file(&file).ok();
    game.expect("compile")
}

#[test]
fn skeletal_glb_is_imported_and_posed_by_clips() {
    let game = compile_skeletal("");
    let mesh = &game.parts["body"];
    let skin = mesh.skin.as_ref().expect("skin survives scale/translate");
    assert_eq!((skin.joints.len(), skin.clips.len()), (2, 3));

    // Rest pose matches the static mesh, including the pipe transform (x = 1 ± 0.5, height 4).
    let bb = mesh.aabb();
    assert!((bb.min[0] - 0.5).abs() < 1e-4 && (bb.max[1] - 4.0).abs() < 1e-4, "{bb:?}");
    assert_eq!(skin.skin(None).0, mesh.positions);

    // "wave" at its midpoint bends the top box 90 degrees around the joint at y = 2.
    let wave = skin.find_clip("WAVE").expect("case-insensitive");
    let (posed, _) = skin.skin(Some((wave, 0.5)));
    let min_x = posed.iter().map(|p| p[0]).fold(f32::MAX, f32::min);
    assert!(min_x < -0.9, "{min_x}");

    // Locomotion by speed (`Armature|idle` matches `idle`; `run` falls back to `walk`).
    let name = |s: f32| skin.clips[skin.select_clip(None, s, 0.0).unwrap().0].name.clone();
    assert_eq!((name(0.0), name(2.0), name(9.0)), ("Armature|idle".into(), "walk".into(), "walk".into()));
    assert_eq!(skin.select_clip(Some(("wave", 0.2)), 9.0, 0.0), Some((wave, 0.2)));
}

#[test]
fn skeletal_play_anim_is_purely_visual() {
    let plain = compile_skeletal("");
    let animated = compile_skeletal(r#"if state.t == 1 { play_anim(me, "wave") }"#);
    let (a, b) = (verify_game(&plain, 0), verify_game(&animated, 0));
    assert_eq!((a.verdict.as_str(), b.verdict.as_str()), ("PASS", "PASS"), "{a:?} {b:?}");
    assert_eq!(a.scenarios[0].state_hash, b.scenarios[0].state_hash);

    // The action outlives the 0.9 s rig window: it lasts as long as its 1 s clip.
    let mut sess = vsdbox_sim::LiveSession::new(&animated, 1).expect("live session");
    for _ in 0..58 {
        sess.step(&vsdbox_abi::InputFrame::default()).expect("step");
    }
    assert!(sess.snapshot().entities.iter().any(|e| e.active_anim.as_ref().is_some_and(|(n, _)| n == "wave")));
}
