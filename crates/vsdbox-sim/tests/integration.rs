use std::path::Path;
use vsdbox_dsl::compile_source;
use vsdbox_sim::verify_game;

fn load_example(rel: &str) -> String {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = manifest.join("../../").join(rel);
    std::fs::read_to_string(&path).expect("failed to read example .vsd")
}

#[test]
fn all_five_reference_microgames_pass_and_are_deterministic() {
    for rel in [
        "examples/01_physics_car.vsd",
        "examples/02_gravity_puzzle.vsd",
        "examples/03_arena_fps.vsd",
        "examples/04_platformer_parkour.vsd",
        "examples/05_demolition_bowling.vsd",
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
