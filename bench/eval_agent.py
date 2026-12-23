#!/usr/bin/env python3
"""Automated 100-point grader for AI-agent-authored .vsd submissions.

Usage:
    python3 bench/eval_agent.py path/to/agent_game.vsd
"""

import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def find_vsdbox_bin() -> Path:
    for profile in ("release", "debug"):
        p = ROOT / "target" / profile / ("vsdbox.exe" if os.name == "nt" else "vsdbox")
        if p.exists():
            return p
    raise FileNotFoundError("vsdbox binary not found; build with `cargo build --release --bin vsdbox`")


def grade_submission(vsd_path: Path) -> dict:
    bin_path = find_vsdbox_bin()
    src = vsd_path.read_text(encoding="utf-8")
    score = 0
    breakdown = {}

    # 1. Layer 1 static + geometry (20 pts)
    chk = subprocess.run([str(bin_path), "check", str(vsd_path), "--json"], capture_output=True, text=True)
    l1_ok = chk.returncode == 0
    wt_leaks = 0
    if l1_ok:
        cjson = json.loads(chk.stdout)
        wt_leaks = sum(1 for g in cjson.get("geometry", []) if g.get("wt") != "ok")
        l1_pts = 20 if wt_leaks == 0 else 10
    else:
        l1_pts = 0
    score += l1_pts
    breakdown["layer1_compile_and_geometry"] = {"points": l1_pts, "max": 20, "wt_leaks": wt_leaks}

    # 2. Layer 2 verify PASS (35 pts) + 3. Determinism across 2 runs (15 pts)
    v1 = subprocess.run([str(bin_path), "verify", str(vsd_path), "--json"], capture_output=True, text=True)
    v2 = subprocess.run([str(bin_path), "verify", str(vsd_path), "--json"], capture_output=True, text=True)
    l2_pts = 0
    det_pts = 0
    if v1.returncode == 0 and v2.returncode == 0:
        r1 = json.loads(v1.stdout)
        r2 = json.loads(v2.stdout)
        if r1.get("verdict") == "PASS" and len(r1.get("scenarios", [])) >= 1:
            l2_pts = 35
        h1 = [s["state_hash"] for s in r1.get("scenarios", [])]
        h2 = [s["state_hash"] for s in r2.get("scenarios", [])]
        if h1 and h1 == h2:
            det_pts = 15
    score += l2_pts + det_pts
    breakdown["layer2_verify_pass"] = {"points": l2_pts, "max": 35}
    breakdown["bit_for_bit_determinism"] = {"points": det_pts, "max": 15}

    # 4. Contract coverage (15 pts: requires/ensures + invariant + fuzz)
    has_req_ens = bool(re.search(r"\b(requires|ensures)\b", src))
    has_inv = bool(re.search(r"\binvariant\s+\w+", src))
    has_fuzz = bool(re.search(r"\bfuzz\s+\w+", src))
    c_pts = (5 if has_req_ens else 0) + (5 if has_inv else 0) + (5 if has_fuzz else 0)
    score += c_pts
    breakdown["contract_coverage"] = {
        "points": c_pts,
        "max": 15,
        "has_requires_ensures": has_req_ens,
        "has_invariant": has_inv,
        "has_fuzz": has_fuzz,
    }

    # 5. Headless PNG render & .vsdpkg packaging (15 pts)
    r_pts = 0
    with tempfile.TemporaryDirectory(prefix="vsdbox_eval_") as tmp:
        png_out = Path(tmp) / "preview.png"
        pkg_out = Path(tmp) / "game.vsdpkg"
        ren = subprocess.run([str(bin_path), "render", str(vsd_path), "--at", "10", "--out", str(png_out)], capture_output=True, text=True)
        if ren.returncode == 0 and png_out.exists() and png_out.stat().st_size > 200:
            r_pts += 7
        pk = subprocess.run([str(bin_path), "pack", str(vsd_path), "--out", str(pkg_out)], capture_output=True, text=True)
        if pk.returncode == 0 and pkg_out.exists() and pkg_out.stat().st_size > 100:
            r_pts += 8
    score += r_pts
    breakdown["render_and_vsdpkg"] = {"points": r_pts, "max": 15}

    return {
        "file": str(vsd_path),
        "score": score,
        "max_score": 100,
        "passed": score >= 85 and l2_pts == 35,
        "breakdown": breakdown,
    }


if __name__ == "__main__":
    if len(sys.argv) < 2:
        print("Usage: python3 bench/eval_agent.py <file.vsd>", file=sys.stderr)
        sys.exit(2)
    res = grade_submission(Path(sys.argv[1]))
    print(json.dumps(res, indent=2))
    sys.exit(0 if res["passed"] else 1)
