# `vsdbox` Engine & Verification Benchmarks

- **Platform:** `Linux x86_64` (4 logical CPUs)
- **Build:** `cargo build --release --bin vsdbox` (binary size: **19536.4 KB**)
- **Method:** Median of 3 runs per micro-game; determinism verified by identical `state_hash` across all runs.

| Micro-game | Lines | Parts (WT) | WASM | `.vsdpkg` | Compile | Sim Headless | Total Ticks | Speedup (60 Hz) | Render 800×450 PNG | Deterministic |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|:---:|
| `01_physics_car` | 145 | 6/6 | 1118 B | 21.8 KB | 0.0 ms | 117.0 ms | 2820 | **401.7x** (24103 t/s) | 128.2 ms | YES (`f44c134ad2…`) |
| `02_gravity_puzzle` | 124 | 6/6 | 1302 B | 16.6 KB | 0.0 ms | 12.0 ms | 360 | **500.0x** (30000 t/s) | 153.3 ms | YES (`397799cd97…`) |
| `03_arena_fps` | 131 | 4/4 | 1201 B | 38.6 KB | 0.0 ms | 98.0 ms | 1920 | **326.5x** (19592 t/s) | 151.4 ms | YES (`cdc74cdc38…`) |
| `04_platformer_parkour` | 112 | 5/5 | 1228 B | 17.6 KB | 0.0 ms | 97.0 ms | 2240 | **384.9x** (23093 t/s) | 124.6 ms | YES (`7320bdbcaf…`) |
| `05_demolition_bowling` | 126 | 5/5 | 1404 B | 32.7 KB | 0.0 ms | 118.0 ms | 1680 | **237.3x** (14237 t/s) | 143.2 ms | YES (`d1ecb9ef0c…`) |
| `06_neon_horizon_endless` | 432 | 11/11 | 4537 B | 272.2 KB | 5.0 ms | 292.0 ms | 3180 | **181.5x** (10890 t/s) | 417.9 ms | YES (`9e09735dc9…`) |
| `07_cs_dust_tactical` | 548 | 14/14 | 6462 B | 161.4 KB | 8.0 ms | 281.0 ms | 2820 | **167.3x** (10036 t/s) | 416.6 ms | YES (`208bb7abba…`) |

## Reproducing
```bash
cargo build --release --bin vsdbox
python3 bench/run_bench.py
```
