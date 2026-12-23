# `vsdbox` Engine & Verification Benchmarks

- **Platform:** `Linux x86_64` (4 logical CPUs)
- **Build:** `cargo build --release --bin vsdbox` (binary size: **19263.0 KB**)
- **Method:** Median of 3 runs per micro-game; determinism verified by identical `state_hash` across all runs.

| Micro-game | Lines | Parts (WT) | WASM | `.vsdpkg` | Compile | Sim Headless | Total Ticks | Speedup (60 Hz) | Render 800×450 PNG | Deterministic |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|:---:|
| `01_physics_car` | 145 | 6/6 | 1001 B | 19.9 KB | 0.0 ms | 107.0 ms | 2820 | **439.3x** (26355 t/s) | 66.7 ms | YES (`0ba2bd356d…`) |
| `02_gravity_puzzle` | 124 | 6/6 | 1180 B | 15.0 KB | 0.0 ms | 16.0 ms | 360 | **375.0x** (22500 t/s) | 62.4 ms | YES (`1629c0205e…`) |
| `03_arena_fps` | 131 | 4/4 | 1079 B | 36.4 KB | 0.0 ms | 107.0 ms | 1920 | **299.1x** (17944 t/s) | 64.1 ms | YES (`648b5bf08a…`) |
| `04_platformer_parkour` | 112 | 5/5 | 1111 B | 16.0 KB | 0.0 ms | 94.0 ms | 2240 | **397.2x** (23830 t/s) | 62.7 ms | YES (`03f3c38091…`) |
| `05_demolition_bowling` | 126 | 5/5 | 1282 B | 30.5 KB | 0.0 ms | 119.0 ms | 1680 | **235.3x** (14118 t/s) | 64.9 ms | YES (`ea201510c7…`) |

## Reproducing
```bash
cargo build --release --bin vsdbox
python3 bench/run_bench.py
```
