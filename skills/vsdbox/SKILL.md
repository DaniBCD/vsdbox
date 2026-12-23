---
name: vsdbox
description: Create, compile, mathematically/physically verify, and visually inspect 3D physics games and mods using the unified vsdbox DSL (.vsd), deterministic Rapier3D + Wasmtime simulator, and zero-GPU headless renderer.
---

# vsdbox Agent Workflow

Use `vsdbox` whenever building or modifying a 3D interactive sandbox game or mod in `.vsd`.

## 1. Learn the compact language spec
Run:
```bash
vsdbox spec
```
Read the full output (~1.3k tokens) before writing your first `.vsd` file.

## 2. Write a `.vsd` mode with contracts, scenarios, and cameras
Every `.vsd` file MUST include:
- `world { ... }` with deterministic `tick_hz` and `seed`.
- `part` definitions (pipe-DSL solids) + `prefab` + `entity` layout.
- At least one named `camera` framing the main gameplay space for visual inspection.
- `state` (mark player-visible metrics with `@hud`) + `fn` with `requires`/`ensures` contracts where invariants matter.
- At least one `invariant` block (e.g., player/objects stay inside world bounds, score non-negative).
- At least one deterministic `scenario` proving the win condition is reachable (`within N => state.status == "won"`), `no_tunneling(...)`, and `capture:` frames.
- At least one `fuzz` block checking `always => all_invariants_hold`.

## 3. Fast Agent Verification & Visual Inspection Loop
1. **Layer 1 (Static + Geometry checks, <50 ms):**
   ```bash
   vsdbox check my_game.vsd --json
   ```
   Fix any type errors, unbounded loops, non-watertight solids (`wt: "leak"`), or near-touch `gap` warnings.
2. **Layer 2 (Deterministic Rapier3D + Wasmtime headless verification + captures):**
   ```bash
   vsdbox verify my_game.vsd --json --capture-dir out/
   ```
   Inspect `verdict`, `scenarios`, `fuzz`, `hud`, `fail_tick`, and `fix_hint`.
3. **Visual Inspection (Zero-GPU headless PNG render):**
   ```bash
   vsdbox render my_game.vsd --cam overview --at 120 --out out/frame.png
   ```
   Open the generated PNGs to verify framing, sightlines, lighting, and object placement.
4. **Human Playtest with Hot-Reload:**
   ```bash
   vsdbox play my_game.vsd --watch
   ```
5. Never weaken a contract or `expect` clause just to make a broken level pass; fix the geometry, physics parameters, or logic instead.
6. Finish only when `vsdbox verify` exits with code 0 (`"verdict": "PASS"`).
