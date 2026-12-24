#!/usr/bin/env python3
"""Reproducible release-mode engine & verification benchmark for vsdbox.

Measures across the reference micro-games:
  - Layer 1 compile time (ms) & WASM size (bytes)
  - Layer 2 headless Rapier3D + Wasmtime simulation time, ticks/sec, and realtime multiplier (Xx)
  - End-to-end CPU 800x450 PNG command time (ms, including compile and replay)
  - Self-contained .vsdpkg cartridge size (bytes)
  - Bit-for-bit determinism across runs (state_hash)

Outputs:
  - bench/results.json
  - bench/RESULTS.md
"""

import argparse
import json
import os
import platform
import re
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXAMPLES = [
    ("01_physics_car", "examples/01_physics_car.vsd", "side_view", 200),
    ("02_gravity_puzzle", "examples/02_gravity_puzzle.vsd", "room_cam", 90),
    ("03_arena_fps", "examples/03_arena_fps.vsd", "arena_cam", 20),
    ("04_platformer_parkour", "examples/04_platformer_parkour.vsd", "side_overview", 80),
    ("05_demolition_bowling", "examples/05_demolition_bowling.vsd", "demo_cam", 60),
    ("06_neon_horizon_endless", "examples/06_neon_horizon_endless.vsd", "chase_cam", 35),
    ("07_cs_dust_tactical", "examples/07_cs_dust_tactical.vsd", "mid_overview_cam", 14),
    ("08_costa_nueve", "examples/08_costa_nueve/main.vsd", "postal", 386),
]
RUNS = 3
IMPORT_LINE = re.compile(r'^\s*import\s+"([^"\n]+)"\s*(?://.*)?$', re.MULTILINE)


def read_example_sources(entry):
    """Read each source once for the benchmark's source and fuzz counts."""
    sources = {}

    def visit(path):
        path = path.resolve(strict=True)
        if path in sources:
            return
        source = path.read_text(encoding="utf-8")
        sources[path] = source
        for imported in IMPORT_LINE.findall(source):
            dep = path.parent / imported
            if not dep.is_file() and not dep.suffix:
                dep = dep.with_suffix(".vsd")
            visit(dep)

    visit(entry)
    return list(sources.values())


def run_cmd(args):
    t0 = time.perf_counter()
    proc = subprocess.run(args, cwd=ROOT, capture_output=True, text=True)
    elapsed_ms = (time.perf_counter() - t0) * 1000.0
    if proc.returncode != 0:
        raise RuntimeError(f"Command failed: {' '.join(args)}\nSTDERR:\n{proc.stderr}\nSTDOUT:\n{proc.stdout}")
    return proc.stdout, elapsed_ms


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--example", choices=[row[0] for row in EXAMPLES])
    parser.add_argument("--output-dir", type=Path, help="Output directory for results.json and RESULTS.md")
    args = parser.parse_args()
    if args.example and not args.output_dir:
        parser.error("--example requires --output-dir to avoid replacing the full results")
    output_dir = args.output_dir or ROOT / "bench"
    output_dir.mkdir(parents=True, exist_ok=True)
    selection = [row for row in EXAMPLES if not args.example or row[0] == args.example]

    bin_path = ROOT / "target" / "release" / ("vsdbox.exe" if os.name == "nt" else "vsdbox")
    if not bin_path.exists():
        print("==> Building release binary `vsdbox`...")
        subprocess.run(["cargo", "build", "--release", "--bin", "vsdbox"], cwd=ROOT, check=True)

    bin_size_kb = bin_path.stat().st_size / 1024.0
    rows = []

    with tempfile.TemporaryDirectory(prefix="vsdbox_bench_") as tmpdir:
        tmp = Path(tmpdir)
        for name, rel_path, cam, render_tick in selection:
            vsd_path = ROOT / rel_path
            sources = read_example_sources(vsd_path)
            lines = sum(len(src.splitlines()) for src in sources)
            words = sum(len(src.split()) for src in sources)
            fuzz_ticks = sum(count_fuzz_ticks(src) for src in sources)

            compile_times = []
            sim_times = []
            verify_wall_times = []
            render_times = []
            render_draw_times = []
            render_encode_times = []
            hashes = set()
            total_ticks = 0
            wasm_bytes = 0
            parts_count = 0
            watertight_ok = 0

            for _ in range(RUNS):
                out, wall_ms = run_cmd([str(bin_path), "verify", rel_path, "--json"])
                rep = json.loads(out)
                assert rep["verdict"] == "PASS", f"{name} did not PASS: {rep}"
                compile_times.append(rep["compile_ms"])
                sim_times.append(rep["sim_ms"])
                verify_wall_times.append(wall_ms)
                wasm_bytes = rep["wasm_bytes"]
                parts_count = len(rep["geometry"])
                watertight_ok = sum(1 for g in rep["geometry"] if g["wt"] == "ok")

                sc_ticks = sum(s["ticks_run"] for s in rep["scenarios"])
                total_ticks = sc_ticks + fuzz_ticks

                sc_hash = ",".join(s["state_hash"] for s in rep["scenarios"])
                hashes.add(sc_hash)

                png_out = tmp / f"{name}.png"
                r_out, r_ms = run_cmd([
                    str(bin_path), "render", rel_path,
                    "--cam", cam, "--at", str(render_tick),
                    "--out", str(png_out), "--json",
                ])
                r_rep = json.loads(r_out)
                render_times.append(r_ms)
                render_draw_times.append(r_rep["draw_ms"])
                render_encode_times.append(r_rep["encode_ms"])

            if len(hashes) != 1:
                raise RuntimeError(f"{name} produced different scenario state hashes across runs")

            pkg_out = tmp / f"{name}.vsdpkg"
            run_cmd([str(bin_path), "pack", rel_path, "--out", str(pkg_out)])
            pkg_bytes = pkg_out.stat().st_size

            med_compile = statistics.median(compile_times)
            med_sim = max(statistics.median(sim_times), 0.1)
            med_wall = statistics.median(verify_wall_times)
            med_render = statistics.median(render_times)
            med_draw = statistics.median(render_draw_times)
            med_encode = statistics.median(render_encode_times)
            ticks_per_sec = total_ticks / (med_sim / 1000.0)
            realtime_x = ticks_per_sec / 60.0

            rows.append({
                "name": name,
                "path": rel_path,
                "lines": lines,
                "words": words,
                "parts": parts_count,
                "watertight_ok": watertight_ok,
                "wasm_bytes": wasm_bytes,
                "vsdpkg_bytes": pkg_bytes,
                "compile_ms": round(med_compile, 2),
                "sim_ms": round(med_sim, 2),
                "verify_wall_ms": round(med_wall, 1),
                "total_ticks": total_ticks,
                "ticks_per_sec": round(ticks_per_sec, 1),
                "realtime_x": round(realtime_x, 1),
                "render_draw_ms": round(med_draw, 1),
                "render_encode_ms": round(med_encode, 1),
                "render_800x450_ms": round(med_render, 1),
                "deterministic": len(hashes) == 1,
                "state_hash": next(iter(hashes)),
            })

    summary = {
        "platform": f"{platform.system()} {platform.machine()}",
        "cpu_count": os.cpu_count(),
        "runs_per_example": RUNS,
        "vsdbox_release_binary_kb": round(bin_size_kb, 1),
        "examples": rows,
    }
    (output_dir / "results.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    write_markdown(summary, output_dir / "RESULTS.md")
    print(f"Wrote {output_dir / 'results.json'} and {output_dir / 'RESULTS.md'}")


def count_fuzz_ticks(src: str) -> int:
    """Parse exact `runs * ticks` from all `fuzz { ... }` blocks in a .vsd file."""
    total = 0
    in_fuzz = False
    runs = 10
    ticks = 240
    depth = 0
    for line in src.splitlines():
        s = line.strip()
        if s.startswith("fuzz "):
            in_fuzz = True
            runs = 10
            ticks = 240
            depth = s.count("{") - s.count("}")
            continue
        if in_fuzz:
            depth += s.count("{") - s.count("}")
            if s.startswith("runs:"):
                try:
                    runs = int(s.split(":")[1].strip().rstrip(","))
                except ValueError:
                    pass
            elif s.startswith("ticks:"):
                try:
                    ticks = int(s.split(":")[1].strip().rstrip(","))
                except ValueError:
                    pass
            if depth <= 0:
                total += runs * ticks
                in_fuzz = False
    return total


def write_markdown(summary: dict, out_path: Path):
    lines = [
        "# `vsdbox` Engine & Verification Benchmarks",
        "",
        f"- **Platform:** `{summary['platform']}` ({summary['cpu_count']} logical CPUs)",
        f"- **Build:** `cargo build --release --bin vsdbox` (binary size: **{summary['vsdbox_release_binary_kb']:.1f} KB**)",
        f"- **Method:** Median of {summary['runs_per_example']} runs per micro-game; determinism checked via the scenario `state_hash` across runs. Render timings separate CPU drawing (`draw_ms`) and PNG encoding (`encode_ms`) from compile/replay.",
        "",
        "| Micro-game | Lines | Parts (WT) | WASM | `.vsdpkg` | Compile | Sim Headless | Total Ticks | Speedup (60 Hz) | Draw 800×450 | PNG Encode | Deterministic |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|:---:|",
    ]
    for r in summary["examples"]:
        det = "YES" if r["deterministic"] else "NO"
        lines.append(
            f"| `{r['name']}` | {r['lines']} | {r['watertight_ok']}/{r['parts']} | "
            f"{r['wasm_bytes']} B | {r['vsdpkg_bytes']/1024:.1f} KB | "
            f"{r['compile_ms']:.1f} ms | {r['sim_ms']:.1f} ms | {r['total_ticks']} | "
            f"**{r['realtime_x']:.1f}x** ({r['ticks_per_sec']:.0f} t/s) | "
            f"{r['render_draw_ms']:.1f} ms | {r['render_encode_ms']:.1f} ms | {det} (`{r['state_hash'][:10]}…`) |"
        )
    lines.extend([
        "",
        "## Reproducing",
        "```bash",
        "cargo build --release --bin vsdbox",
        "python3 bench/run_bench.py",
        "```",
        "",
    ])
    out_path.write_text("\n".join(lines), encoding="utf-8")


if __name__ == "__main__":
    main()
