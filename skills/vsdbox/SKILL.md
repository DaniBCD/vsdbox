---
name: vsdbox
description: Create, compile, mathematically/physically verify, and visually inspect 3D and 2D physics games and mods using the unified vsdbox DSL (.vsd), deterministic Rapier3D + Wasmtime simulator, and zero-GPU headless PNG/GIF renderer.
---

# vsdbox Agent Workflow

Use `vsdbox` whenever building or modifying a 3D or 2D interactive game or mod in `.vsd`.

## 1. Learn the compact language spec
Run:
```bash
vsdbox spec
```
Read the full output (~1.5k tokens) before writing your first `.vsd` file.

## 2. Authoring a high-quality `.vsd` game
Every `.vsd` game SHOULD leverage the full modern engine toolkit:
- **World & Atmosphere:** `world { title, gravity, tick_hz, bounds, sky: "day"|"sunset"|"night"|"studio"|"flat", weather: "auto"|"none"|"rain"|"snow"|"fireflies"|"ash", seed }` (plus runtime `set_sky(name)` / `set_weather(name)`).
- **Rich Geometry & Assets:**
  - Pipe-DSL CSG solids (`box`, `sphere`, `cyl`, `cone`, `torus`, `extrude`, `revolve`, `tube`, `terrain`, `add`, `cut`, `at`, `rot`, `scale`, `mat(..., metallic, roughness, clearcoat, pattern, emissive, opacity, texture="assets/img.png")`).
  - **2D PNG Sprites:** `sprite("assets/hero.png", w, h[, depth])` with alpha cutout & `.vsdpkg` embedding.
  - **External 3D Meshes:** `import_glb("assets/model.glb"[, scale=1.0])` (pure-Rust glTF/GLB importer).
  - **Articulated Animated Characters:** `rig: character("adventurer"|"tactical"|"cyber"|"knight"|"mech"|"stylized_2d", primary="#...", secondary="#...", accent="#...", weapon="none"|"sword"|"rifle"|"staff"|"blaster", pack="none"|"backpack"|"cape"|"jetpack", scale=1.0)` on prefabs or `player`, paired with automatic walk/run/jump cycles and `play_anim(ent, "shoot"|"slash"|"hurt"|"celebrate"|"wave")`.
- **Gameplay, AI & Juice:**
  - 3D (`fps`, `tps`, `vehicle`) and native 2D (`side2d`, `topdown2d`) player modes, with FPS viewmodel + `crosshair: true/false`, TPS orbital mouse camera, and smooth follow cameras (`camera { follow: ..., offset: (x, y, z), smooth: 8.0, ortho: ... }`).
  - Deterministic moving kinematic platforms (`set_pos` automatically carries riders).
  - Built-in NPC AI (`has_los(from_pos, to_pos)`, `move_towards(ent, target, speed)`, `steer_avoid(ent, target, speed[, avoid_dist])`) + floating 3D `set_healthbar(ent, cur, max[, "#rrggbb"])`.
  - Juice & Audio (purely visual/audio, zero impact on `state_hash`): `vfx(...)`, `camera_shake(intensity[, dur])`, `hitstop(ms)`, `floating_text(msg, pos[, color])`, `sfx(...)`, `music("sanctuary"|"action"|"synthwave"|"chiptune"|"ambient"|"stop"[, vol])`, `dialogue(speaker, text[, dur])`, `toast(msg[, dur])`.
  - Modular multi-file projects via `import "arena.vsd"`, `group name { ... }` + `load_group(name)` / `unload_group(name)`, and unified `hud { ... }` widgets (text, bar, table, banner).
- **Formal Contracts, Scenarios & Fuzzing:**
  - `state` (mark metrics with `@hud`, plus `score` for persistent Launcher High Scores) + `fn` with `requires`/`ensures`.
  - `invariant` blocks + deterministic `scenario` (supports `init: { ... }` to jump straight to any level/stage, `within N => ...`, `no_tunneling(...)`, `capture:`) + `fuzz` block.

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
3. **Visual Inspection (Zero-GPU headless PNG & Animated GIF Clips):**
   ```bash
   vsdbox render my_game.vsd --cam overview --at 120 --out out/frame.png
   vsdbox clip my_game.vsd --scenario main_run --cam overview --fps 15 --out out/preview.gif
   ```
   Open generated PNGs/GIFs to verify framing, character rigs, lighting, HUD, and motion. (When using the MCP server `vsdbox mcp`, call `vsdbox_spec`, `vsdbox_check`, `vsdbox_verify`, `vsdbox_render`, and `vsdbox_clip`.)
4. **Human Playtest with Hot-Reload & Packaging:**
   ```bash
   vsdbox play my_game.vsd --watch
   vsdbox pack my_game.vsd --out my_game.vsdpkg
   ```
5. Never weaken a contract or `expect` clause just to make a broken level pass; fix the geometry, physics parameters, or logic instead.
6. Finish only when `vsdbox verify` exits with code 0 (`"verdict": "PASS"`).
