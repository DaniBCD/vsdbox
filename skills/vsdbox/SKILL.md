---
name: vsdbox
description: Create, compile, and mathematically/physically verify 3D physics games and mods using the unified vsdbox DSL (.vsd) and deterministic Rapier3D + Wasmtime headless simulator.
---

# vsdbox Agent Workflow

Use `vsdbox` whenever building or modifying a 3D interactive sandbox game or mod in `.vsd`.

## 1. Learn the compact language spec
Run:
```bash
vsdbox spec
```
Read the full output (~1.3k tokens) before writing your first `.vsd` file.

## 2. Write a `.vsd` mode with contracts and scenarios
Every `.vsd` file MUST include:
- `world { ... }` with deterministic `tick_hz` and `seed`.
- `part` definitions (pipe-DSL solids) + `prefab` + `entity` layout.
- `state` (mark player-visible metrics with `@hud`) + `fn` with `requires`/`ensures` contracts where invariants matter.
- At least one `invariant` block (e.g., player/objects stay inside world bounds, score non-negative).
- At least one deterministic `scenario` proving the win condition is reachable (`within N => state.status == "won"`) and `no_tunneling(...)`.
- At least one `fuzz` block checking `always => all_invariants_hold`.

## 3. Fast Agent Verification Loop
1. **Layer 1 (Static + Geometry checks, <50ms):**
   ```bash
   vsdbox check my_game.vsd --json
   ```
   Fix any type errors, unbounded loops, non-watertight solids (`wt: "leak"`), or near-touch `gap` warnings.
2. **Layer 2 (Deterministic Rapier3D + Wasmtime headless verification):**
   ```bash
   vsdbox verify my_game.vsd --json
   ```
   Inspect `verdict`, `scenarios`, `fuzz`, `hud`, `fail_tick`, and `fix_hint`.
3. Never weaken a contract or `expect` clause just to make a broken level pass; fix the geometry, physics parameters, or logic instead.
4. Finish only when `vsdbox verify` exits with code 0 (`"verdict": "PASS"`).
