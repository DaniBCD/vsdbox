# vsdbox DSL Compact Spec (`vsdbox spec` — v0.2)

> Note: Kept in concise English for minimal LLM token usage (~1,450 tokens).  
> Run `vsdbox check file.vsd --json` (static + geometry) or `vsdbox verify file.vsd --json` (headless sim + contracts).

## Conventions
- Right-handed Y-up (`+X` right, `+Y` up, `-Z` forward). Units: meters, kg, seconds, degrees.
- Deterministic & total: no `null` (use `opt<T>`), no unbounded `while`, no recursion, fixed timestep.
- Multi-file modules: `import "relative/path.vsd"` at top level (any filenames/subfolders; relative to the importing file; diamond imports deduplicated; cycles rejected; single `world` block across all files; `state` blocks merge). Compiles to one `.vsdpkg` and `--watch` reloads on any imported file change.
- Comments: `// ...`

## Types
- Primitives: `i32`, `f32`, `bool`, `str`, `vec3` `(x,y,z)`, `color` `"#rrggbb"`, `entity`, `Hit`.
- Bounded collections & options: `opt<T>` (`some(v)` | `none`), `list<T, N>` (in `state`, init `[]`, `T` in `i32|f32|bool|str|entity|vec3`, `N <= 1024`), `enum`, `struct`.
- Numeric casts: `f32(x)`, `i32(x)`.
- `Hit` fields (from `if let h = raycast(...)`): `h.entity: entity`, `h.dist: f32`, `h.point: vec3`, `h.normal: vec3`.

## 1. World
```vsd
world {
  title: "My Mode"
  space: "3d"                     // "3d" (default) | "2d" (locks dynamic bodies to XY plane, Z=0)
  gravity: (0, -9.81, 0)
  tick_hz: 60                     // 30 | 60 | 120
  bounds: [-150..150, -20..150, -150..150]
  sky: "day"                      // "day" | "sunset" | "night" | "studio" | "flat" (clean 2D backdrop, zero fog)
  weather: "auto"                 // "auto" | "none" | "rain" | "snow" | "fireflies" | "ash"
  seed: 42
  fuel_per_tick: 50000
}
```

## 2. Geometry (`part`, pipe-DSL)
3D Primitives: `box(w,h,d)`, `rounded_box(w,h,d,r=0.12,segs=2)`, `capsule(r,h,segs=16)`, `cyl(r,h,segs=24)`, `sphere(r,segs=24)`, `cone(r,h,segs=24)`, `plane(w,d)`, `terrain(w,d,seed=42,amp=2.5,freq=0.08,segs=24)` (watertight procedural heightfield; `collider: auto` uses exact `trimesh`), `torus(major,minor,segs=24,tube_segs=14)`, `extrude([(x,z),...], height)`, `revolve([(r,y),...], segs=24)`, `tube([(x,y,z),...], radius, segs=12)`, `import_glb("path/to/model.glb")` (pure-Rust glTF 2.0 binary importer preserving authored `NORMAL`, `TEXCOORD_0`, and embedded PNG `baseColorTexture`; auto-watched and bundled into `.vsdpkg`).  
2D XY & PNG Sprite Primitives (watertight): `rect(w,h,depth=0.4)`, `circle(r,segs=24,depth=0.4)`, `capsule2d(r,h,segs=16,depth=0.4)`, `poly([(x,y),...], depth=0.4)`, `sprite("assets/hero.png", w, h[, depth=0.06])` (pure-Rust PNG RGBA decoder with alpha cutout, `--watch` tracking, and `.vsdpkg` embedding).  
Pipe ops (`|`): `at(x,y,z)`, `layer(z)` (2D depth layer = `at(0,0,z)`), `rot(rx,ry,rz)`, `scale(sx,sy,sz)`, `add(p)` / `join(p)` (preserves per-subpart materials), `cut(p)` / `intersect(p)` (exact watertight CSG), `mirror(x|y|z)`, `array(n, step=(dx,dy,dz))`, `bevel(all|vertical|top|bottom, r, segs=4)`, `smooth(angle=60.0)` / `flat()` (auto-smooth crease angle; default `42°`), `mat(color, metallic=0.0, roughness=0.5, emissive=0.0, opacity=1.0, clearcoat=0.0, pattern="solid", scale=1.0, texture="assets/img.png")`.  
Patterns (15, with procedural Normal + Roughness/Metallic maps): `"solid"`, `"asphalt"`, `"grid"`, `"windows"`, `"metal"`, `"carbon"`, `"checker"`, `"concrete"`, `"hex"`, `"brick"`, `"wood"`, `"grass"`, `"water"`, `"sand"`, `"marble"`.  
Parameterized parts (`i32|f32|bool|str|color|vec3`) are monomorphized and deduplicated at compile time:
```vsd
part hills = terrain(48, 48, seed=17, amp=2.1, freq=0.07, segs=24) | smooth(68) | mat("#3b7c46", pattern="grass")
part ship = extrude([(0,-1.5),(1,0.8),(-1,0.8)], 0.3) | mat("#cbd5e1", metallic=0.85, clearcoat=1.0, pattern="carbon")
  | add(cyl(0.2, 0.4) | at(0, 0, 1.0) | mat("#22d3ee", emissive=1.4))
part crate_mesh(col: color, h: f32) = box(1.0, h, 1.0) | mat(col)
part hero_2d = sprite("assets/hero.png", 1.2, 1.2) | layer(0.0)
part external_prop = import_glb("assets/relic.glb") | scale(1.2)
```
Static checks automatically report: `wt` (watertight), `vol`, `bbox`, `gap` warnings (`<0.02m` near-misses), and initial overlaps.

## 3. Prefabs, Articulated Characters, Entities, Repeat, Groups, Joints, Player, Lights, Camera
```vsd
prefab crate(col: color, h: f32) {
  mesh: crate_mesh(col, h)
  body: dynamic(mass=20.0)        // static | dynamic(mass=...) | kinematic (auto-carries riders!) | decorative (no collider)
  collider: box                   // auto | box | sphere | capsule | convex | trimesh
  trigger: false                  // true => sensor only, fires on_trigger
  destructible: false             // true => destroyed by explode() with real collider removal + "destructible" tag
  anim: spin_bob(90, 0.2, 2.0)    // optional visual-only anim: spin | bob | spin_bob | pulse | none
  trail: "#38e8ff"                // optional visual-only glowing motion trail hex color
  friction: 0.7
  restitution: 0.1
  tags: ["movable"]
  fields: { hp: i32 = 100 }
}
prefab knight_npc {               // 6-limb articulated procedural character with automatic walk/run/jump/action animation
  rig: character("knight", primary="#c8d0dc", secondary="#2b303a", accent="#ff6b35", weapon="sword", pack="cape", scale=1.0)
  // styles: "adventurer"|"tactical"|"cyber"|"knight"|"mech"|"stylized_2d"
  // weapon: "none"|"rifle"|"blaster"|"sword"|"staff"; pack: "none"|"backpack"|"cape"|"jetpack"
  body: dynamic(mass=70.0), collider: capsule, tags: ["enemy"]
}
entity c1: crate("#ff6b6b", 1.2) at (0, 2, -5) rot (0, 45, 0)
repeat i in 0..5 {                // compile-time static unrolling (top-level or inside group; nestable, max 512)
  entity : crate("#22c55e", 1.0) at (i * 2.0, 0.5, -8)
}
group level_2 {                   // declarative level/stage group (spawned on demand via load_group)
  repeat x in -2..3 { entity : crate("#38bdf8", 1.0) at (x * 2.0, 1, -6) }
}

joint j1: wheel {                 // fixed | hinge | ball | slider | wheel
  chassis: car, wheel: w_fl, anchor: (-1, -0.2, -1.2), axis: (1, 0, 0),
  suspension_rest: 0.3, stiffness: 25000.0, damping: 3000.0, steerable: true, driven: true
}

player hero {
  mode: fps                       // fps (3D viewmodel + crosshair) | tps (orbital mouse cam) | side2d | topdown2d | vehicle(target=car)
  mesh: ship                      // optional custom visual `part` for the player
  rig: character("adventurer", weapon="blaster", pack="jetpack")  // or articulated 6-limb character rig
  crosshair: true                 // optional reticle toggle (defaults true in fps)
  spawn: (0, 1.2, 0), speed: 7.0, jump: 6.5, height: 1.8, radius: 0.35
}
light neon_gate { at: (0, 8, -10), color: "#ec4899", intensity: 24.0, radius: 30.0 }
camera overview { at: (15, 12, 15), look: (0, 1, 0), fov: 55 }
camera follow_cam { at: (0, 4, 10), look: (0, 1, 0), follow: hero, offset: (0, 3.5, 8.0), smooth: 8.0 }
camera cam_2d { at: (0, 1.5, 20), look: (0, 1.5, 0), ortho: 12.0, follow: hero }
```

## 4. State, Unified HUD, Functions & Events
```vsd
state {
  @hud score: i32 = 0             // `@hud score` also auto-records persistent High Scores in the Desktop Launcher
  @hud hp: i32 = 100
  @hud status: str = "playing"
  @hud scorecard: list<i32, 9> = [] // @hud lists render as tables / JSON arrays
  enemies: list<entity, 16> = []
}

hud {                               // optional: renders identically in `vsdbox render` (opt-out: --no-hud) & Bevy client
  bar hp label="HP" max=100 color="#22c55e"
  text score label="Score" color="#38bdf8"
  table scorecard label="Scores"
  banner status label="VICTORY!" when="won" color="#f59e0b"
}

fn clamp_hp(hp: i32, dmg: i32) -> i32
  requires dmg >= 0 && hp >= 0
  ensures result >= 0 && result <= hp
{
  if hp - dmg < 0 { 0 } else { hp - dmg }
}

on_init { ... }
on_tick(dt) { ... }               // fixed dt = 1.0 / tick_hz
on_input(inp) { ... }             // inp.move (vec3), inp.look_yaw, inp.look_pitch (f32 rad), inp.jump, inp.fire, inp.use, inp.alt
// inp.move = input axes, NOT world axes, each in [-1,1]: x=+1 right, z=+1 forward (W).
// fps/tps at look_yaw=0: forward is world -Z, so velocity = (move.x, _, -move.z) * speed.
// topdown2d: z=+1 is up (+Y).
on_collide(a, b, impulse) { ... }
on_trigger(zone, other) { ... }
```
Loops must be statically bounded: `for i in 0..16 { ... }` or `for e in state.enemies { ... }`.  
List methods on `state.<list>`: `.len() -> i32`, `.push(v) -> bool` (false if full), `.get(i) -> T`, `.set(i, v)`, `.remove_swap(i)`, `.clear()` (out-of-bounds traps with `E_BOUNDS_EXCEEDED`).

Animated GLB: `import_glb` keeps skins + TRS clips (LINEAR/STEP), visual only. Clips `idle`/`walk`/`run` auto-play by speed; `play_anim(e, "clip")` plays any clip once. Model faces +Z. Only `at`/`rot`/`scale` keep the skeleton; collider = rest pose.

## 5. Host Stdlib
- Physics: `pos(e)`, `vel(e)`, `rot(e)` (Euler deg), `set_pos(e, v)` (moving kinematic platforms automatically carry riders deterministically), `set_vel(e, v)`, `set_rot(e, deg)`, `apply_force(e, v)`, `apply_impulse(e, v)`, `set_gravity(v)`, `set_wheel_drive(joint, torque, steer_deg)`.
- World, Destruction & NPC AI (deterministic): `spawn(prefab, at, rot) -> opt<entity>`, `despawn(e)`, `load_group(name)`, `unload_group(name)`, `unload_groups()`, `has_tag(e, tag)`, `raycast(orig, dir, max_dist) -> opt<Hit>`, `has_los(from, to) -> bool` (unobstructed line-of-sight query), `move_towards(e, target, speed)`, `steer_avoid(e, target, speed[, avoid_dist=2.2])` (multi-feeler obstacle avoidance in 3D XZ or 2D XY), `explode(center, radius, force) -> i32` (despawns `destructible: true` colliders in radius, pushes dynamic bodies, and auto-emits explosion VFX + SFX + hitstop + camera shake), `count_in_radius(center, radius, tag) -> i32`, `find_in_radius(center, radius, tag) -> opt<entity>`.
- Visual VFX, Atmosphere, Comms, Articulated Actions, Healthbars & Procedural Audio (purely cosmetic, never affects physics or `state_hash`): `vfx(kind, at[, color[, scale]])` (`"explosion"|"sparks"|"smoke"|"ring"|"hit"|"dust"`), `camera_shake(intensity[, duration])`, `floating_text(msg, at[, color])`, `hitstop(ms)`, `sfx(kind[, pitch[, volume]])` (`"explosion"|"laser"|"jump"|"pickup"|"hit"|"win"|"click"`), `music(track[, volume=0.45])` (pure-Rust looping procedural BGM: `"sanctuary"|"action"|"synthwave"|"chiptune"|"ambient"|"stop"`), `dialogue(speaker, text[, duration=3.5])`, `toast(msg[, duration=2.5])`, `set_sky(name)`, `set_weather(name)` (`"auto"|"none"|"rain"|"snow"|"fireflies"|"ash"`), `play_anim(e, kind)` (`"shoot"|"slash"|"hurt"|"celebrate"|"wave"`), `set_healthbar(e, cur, max[, color])` (floating 3D healthbar above entity in both CPU renders and Bevy client; pass `max <= 0` to hide).
- Math/RNG (deterministic `libm`): `f32(x)`, `i32(x)`, `sin(rad)`, `cos(rad)`, `atan2(y, x)`, `sqrt(x)`, `floor(x)`, `ceil(x)`, `clamp`, `abs`, `min`, `max`, `len`, `norm`, `dot(a, b)` / `a.dot(b)`, `cross(a, b)` / `a.cross(b)`, `dist(a, b)` / `a.dist(b)`, `rand_f32()`, `rand_range(a, b)`.

## 6. Contracts, Scenarios & Fuzzing
```vsd
invariant valid_score { state.score >= 0 }  // must be pure (no state mutations / side effects)

scenario smoke_win {
  seed: 42
  init: { level: 9 }              // optional: pre-set state fields before `on_init` runs
  ticks: 480
  inputs: [ at 0..300 => { move: (0, 0, 1) } ]
  expect: [
    within 480 => state.status == "won",
    always => pos(hero).y > -5.0,
    no_tunneling(hero)
  ]
  capture: [ at 120 cam overview -> "mid.png" ]
}

fuzz random_play {
  runs: 10
  ticks: 240
  actions: ["move", "jump", "use", "fire"]
  expect: [ always => all_invariants_hold ]
}
```
Implicit invariants always checked: `no_nan_transforms`, `within_fuel_budget`, `no_initial_penetration`.

## Agent Loop
1. Write/edit `.vsd`.
2. Run `vsdbox check game.vsd --json` to fix syntax, types, and geometry warnings (`wt`, `gap`, `overlap`).
3. Run `vsdbox verify game.vsd --json` to run scenarios, contracts, and fuzzing.
4. Optionally inspect PNGs (`vsdbox render`) or animated GIF clips (`vsdbox clip game.vsd --out demo.gif`, zero GPU / zero ffmpeg; also exposed via MCP as `vsdbox_clip`). Repeat until `verdict == "PASS"`.


