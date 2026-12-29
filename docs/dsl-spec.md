# Especificación del Lenguaje Unificado `vsdbox` (`.vsd`) — v0.1

> **Versión:** 0.1-draft  
> **Extensión de archivo:** `.vsd`  
> **Target de compilación:** WebAssembly determinista (`wasm32`, ABI `vsdbox-abi-v1`) + geometría GLB/colliders

---

## 1. Filosofía de Diseño

El lenguaje `.vsd` está diseñado específicamente para ser **escrito, depurado y verificado de forma autónoma por agentes de IA**, no para maximizar azúcar sintáctico humano. Sus cinco principios rectores son:

1. **Unificado (Geometría + Física + Lógica + Contratos):** Un único archivo `.vsd` (o módulo multi-archivo con `import`) describe los modelos 3D procedurales, los colliders, la física continua, el estado de juego, las reglas reactivas y los contratos de verificación.
2. **Compacto en tokens:** Toda la especificación operativa (`spec/SPEC.md`) cabe en ~1.500 tokens para entrar en el contexto de cualquier agente sin degradar el razonamiento.
3. **Determinista por construcción:** Sin acceso a reloj de pared, sin hilos, sin entropía externa, sin iteración sobre mapas con orden aleatorio. El mismo `.vsd` + misma semilla + mismos inputs produce el mismo hash de estado bit a bit.
4. **Total y seguro (sin `null` ni bucles infinitos):** No existen punteros ni `null` (se usa `opt<T>`), las colecciones tienen capacidad máxima estática (`list<T, N>`), los bucles están acotados y el runtime WASM impone presupuesto de *fuel* por tick.
5. **Verificable en 2 capas:**
   - **Capa 1 (Estática):** tipos, totalidad, límites de recursos y checks geométricos/espaciales al estilo `Bndrwe/bob` (`WT`, `gap`, `bbox`, `overlap`).
   - **Capa 2 (Dinámica headless):** contratos `requires`, `ensures`, `invariant`, bloques `scenario` y `fuzz` ejecutados en simulación física determinista a >500x velocidad real.

---

## 2. Convenciones Base

- **Sistema de coordenadas:** Mano derecha, **Y-up** (`+X` derecha, `+Y` arriba, `-Z` adelante).
- **Unidades físicas (SI):** distancias en metros (`m`), masa en kilogramos (`kg`), tiempo en segundos (`s`), ángulos de usuario en grados (`deg`).
- **Comentarios:** `// comentario de línea`.
- **Identificadores:** `[a-zA-Z_][a-zA-Z0-9_]*`.

---

## 3. Sistema de Tipos

### 3.1 Tipos primitivos y geométricos

| Tipo | Descripción | Notas de determinismo |
|---|---|---|
| `i32` | Entero con signo de 32 bits | Overflow atrapado (trap en verificación) o explícito con `wrapping_add` |
| `f32` | Coma flotante determinista de 32 bits | Operaciones trascendentes vía `libm` determinista; `NaN`/`Inf` disparan fallo de invariante |
| `bool` | Booleano (`true` / `false`) | — |
| `str` | Cadena inmutable (máx. 256 bytes en estado) | Solo para tags, nombres y mensajes HUD |
| `vec3` | Vector `(f32, f32, f32)` | Soporta `+`, `-`, `* f32`, `.x`, `.y`, `.z`, `len()`, `norm()`, `dot()`, `cross()`, `dist()` |
| `color` | Color sRGB `"#rrggbb"` o `(r, g, b)` | Valores `[0.0..1.0]` |
| `entity` | Handle tipado de una instancia física/escena | Válido solo si existe; `opt<entity>` para referencias opcionales |

### 3.2 Tipos compuestos y acotados

- `opt<T>`: valor opcional (`some(v)` | `none`), desempaquetado seguro con `if let x = expr { ... }`.
- `list<T, N>`: lista de tamaño máximo estático `N` (ej. `list<entity, 64>`). Evita asignaciones sin cota en memoria WASM.
- `enum Name { A, B, C }`: enumeraciones algebraicas simples.
- `struct Name { field: Type, ... }`: registros por valor.

---

## 4. Bloques de Nivel Superior

Un juego puede vivir en un único `.vsd` o dividirse libremente en múltiples archivos y subcarpetas con `import`:

```vsd
import "arena.vsd"
import "systems/combat.vsd"
import "../shared/helpers.vsd"
```

- **Sin nombres obligatorios ni estructura fija:** cualquier archivo puede importar otros por ruta relativa al archivo que importa (si se omite `.vsd`, se prueba `<ruta>.vsd`).
- **Determinismo e idempotencia:** los imports se expanden en preorden determinista; los imports en diamante se incluyen una sola vez; los ciclos se rechazan con `E_IMPORT_CYCLE`.
- **Fusión limpia:** solo puede existir un bloque `world { ... }` en todo el proyecto (`E_DUPLICATE_WORLD`); los bloques `state { ... }` repartidos en varios archivos se fusionan de forma continua en memoria WASM (sin campos duplicados).
- **Un solo `.vsdpkg` y `--watch`:** `vsdbox pack main.vsd --out juego.vsdpkg` empaqueta todo el proyecto en un único cartucho autónomo, y `vsdbox play main.vsd --watch` recarga automáticamente al modificar cualquiera de los archivos importados.

### 4.1 `world` — Configuración global del mundo

```vsd
world {
  title: "Nombre del modo"
  space: "3d"                      // "3d" (por defecto) | "2d" (física bloqueada en el plano XY, Z=0)
  gravity: (0, -9.81, 0)
  tick_hz: 60                      // paso fijo obligatorio (30, 60 o 120)
  bounds: [-150..150, -20..150, -150..150]
  sky: "day"                       // "day" | "sunset" | "night" | "studio" | "flat" (fondo 2D limpio sin niebla)
  seed: 42
  fuel_per_tick: 50000             // límite máximo de instrucciones WASM por tick
}
```

### 4.2 `part` — Sub-lenguaje de Geometría 3D/2D Procedural (Pipe-DSL)

Inspirado directamente en `Bndrwe/bob` (Sculta-Pipe), permite al agente construir meshes 3D o sprites/capas 2D limpios encadenando operaciones con `|`:

```vsd
part chassis = box(2.2, 0.5, 4.2)
  | bevel(vertical, 0.12, segs=4)
  | cut(box(1.6, 0.35, 1.5) | at(0, 0.25, -0.3))
  | mat("#d93829", metallic=0.4, roughness=0.35)

part hero_2d = capsule2d(0.35, 1.4) | mat("#38bdf8") | layer(0.0)
```

**Primitivas v0.2:**
- 3D básicas: `box(w, h, d)`, `rounded_box(w, h, d, r=0.12, segs=2)`, `capsule(r, h, segs=16)`, `cyl(r, h, segs=24)`, `sphere(r, segs=24)`, `cone(r, h, segs=24)`, `plane(w, d)`.
- 3D avanzadas (sólidos *watertight*) e importación de modelos externos:
  - `import_glb("ruta/modelo.glb")` — importador puro en Rust de modelos glTF 2.0 binarios (`.glb`, con jerarquía de nodos, múltiples materiales PBR y triangulación). Se resuelve respecto al archivo `.vsd` que lo importa, se monitoriza automáticamente en `--watch` y se empaqueta dentro del `.vsdpkg`.
  - `terrain(w, d, seed=42, amp=2.5, freq=0.08, segs=24)` — terreno procedural orgánico cerrado (*watertight* con base y paredes laterales); con `collider: auto` usa automáticamente `trimesh` exacto en Rapier3D.
  - `torus(major_r, minor_r, segs=24, tube_segs=14)` — toroide en plano XZ.
  - `extrude([(x0, z0), ...], height)` — extrusión de polígono 2D arbitrario (cóncavo o convexo) con triangulación *ear-clipping*.
  - `revolve([(r0, y0), ...], segs=24)` — torneado de perfil 2D alrededor del eje Y con tapas cerradas.
  - `tube([(x0, y0, z0), ...], radius, segs=12)` — barrido tubular sobre polilínea 3D con marcos de transporte paralelo (Bishop).
- **2D nativas en plano XY (*watertight*):**
  - `rect(w, h, depth=0.4)` — rectángulo 2D en el plano XY.
  - `circle(r, segs=24, depth=0.4)` — disco/círculo 2D en el plano XY.
  - `capsule2d(r, h, segs=16, depth=0.4)` — cápsula/píldora 2D vertical en XY.
  - `poly([(x0, y0), ...], depth=0.4)` — polígono arbitrario cóncavo o convexo en el plano XY.

**Operaciones pipe (`|`):**
- Transformaciones: `at(x, y, z)`, `layer(z)` (capa Z para fondos/*parallax* 2D), `rot(rx, ry, rz)`, `scale(sx, sy, sz)`.
- Booleanas y composición: `add(part)` / `join(part)` (conservan los materiales independientes de cada sub-pieza), `cut(part)` / `intersect(part)` (CSG booleano exacto en `f64` con resolución de *T-junctions* y estanqueidad garantizada), `mirror(x|y|z)`, `array(n, step=(dx, dy, dz))`.
- Detalle y normales: `bevel(all|vertical|top|bottom, r, segs=4)`, `smooth(angle=60.0)` / `flat()` (suavizado automático de normales por ángulo de arista, `42°` por defecto).
- Material PBR + mapas procedurales (Normal Map + Roughness/Metallic Map + Clearcoat): `mat(color, metallic=0.0, roughness=0.5, emissive=0.0, opacity=1.0, clearcoat=0.0, pattern="solid", scale=1.0)` con 15 patrones: `"solid"`, `"asphalt"`, `"grid"`, `"windows"`, `"metal"`, `"carbon"`, `"checker"`, `"concrete"`, `"hex"`, `"brick"`, `"wood"`, `"grass"`, `"water"`, `"sand"`, `"marble"`.

**Personajes articulados (`rig:`), VFX, Game Feel y Audio Procedural (puramente cosméticos, no alteran física ni `state_hash`):**
- `rig: character(style, primary=..., secondary=..., accent=..., weapon=..., pack=..., scale=...)` en `player` o `prefab` — genera un personaje articulado de 6 miembros (*Torso*, *Head*, *LeftArm*, *RightArm*, *LeftLeg*, *RightLeg*) con estilos `"adventurer"`, `"tactical"`, `"cyber"`, `"knight"`, `"mech"` o `"stylized_2d"`, armas (`"none"`, `"rifle"`, `"blaster"`, `"sword"`, `"staff"`) y mochila/capa (`"none"`, `"backpack"`, `"cape"`, `"jetpack"`). Se anima automáticamente al respirar, caminar, correr y saltar tanto en CPU (`vsdbox render` / `vsdbox clip`) como en Bevy (`vsdbox play`).
- `play_anim(entity, kind)` — dispara animaciones de acción sobre personajes articulados (`"shoot"`, `"slash"`, `"hurt"`, `"celebrate"`, `"wave"`).
- `set_healthbar(entity, cur, max[, color])` — barra de vida 3D flotante sobre la entidad en CPU y Bevy (`max <= 0` la oculta).
- `sprite("assets/hero.png", w, h[, depth=0.06])` y `mat(..., texture="assets/poster.png")` — decodificador PNG RGBA en Rust puro con recorte alfa (*alpha cutout*), recarga automática con `--watch` y empaquetado embebido en `.vsdpkg` (renderizado tanto en CPU como en Bevy).
- `world { weather: "auto"|"none"|"rain"|"snow"|"fireflies"|"ash" }`, `set_sky(name)` y `set_weather(name)` — clima ambiental declarativo y cambios dinámicos de cielo/clima en tiempo real (puramente visuales, sin alterar `state_hash`).
- `vfx(kind, at[, color[, scale]])` — emite ráfagas visuales (`"explosion"`, `"sparks"`, `"smoke"`, `"ring"`, `"hit"`, `"dust"`) renderizadas como partículas 3D/2D + ondas expansivas + flashes en Bevy y *billboards* volumétricos con luz transitoria en CPU.
- `camera_shake(intensity[, duration])` y `hitstop(ms)` — sacudida de cámara amortiguada y micro-pausa de impacto en Bevy (disparadas también automáticamente por `explode()`).
- `floating_text(msg, at[, color])` — texto flotante de combate/puntuación proyectado en mundo (`"+500 RELIC!"`, `"BOOM!"`) tanto en Bevy como en renders/GIFs CPU.
- `dialogue(speaker, text[, duration=3.5])` y `toast(msg[, duration=2.5])` — cajas de diálogo cinemáticas y avisos *toast* renderizados de forma unificada en CPU (`vsdbox render` / `vsdbox clip`) y en Bevy (`vsdbox play`).
- `sfx(kind[, pitch[, volume]])` y `music(track[, volume=0.45])` — sintetizadores de audio y música procedural en bucle sin assets (`"sanctuary"`, `"action"`, `"synthwave"`, `"chiptune"`, `"ambient"`, `"stop"`), silenciables con `M` en el cliente.
- Propiedades visuales en `prefab`: `anim: spin|bob|spin_bob|pulse` (o parametrizadas como `spin_bob(95.0, 0.22, 1.8)`) y `trail: "#rrggbb"` (estela luminosa automática tras entidades en movimiento).

**Checks geométricos automáticos (Capa 1):**
Cada `part` evaluado reporta automáticamente en JSON:
- `WT` (`ok` / `leak`): si el sólido es cerrado (*watertight*) y *manifold*.
- `vol` y `bbox`: volumen y caja envolvente `[min..max]`.
- `gap_warnings`: aviso si dos sub-partes en un `join` o prefab casi se tocan (`0 < gap < 0.02 m`) sin estar unidas (detecta piezas flotantes).
- `collider_fit`: error si el collider elegido degenera (volumen <= 0 o escala inválida).

### 4.3 `prefab`, `entity`, `repeat` y `group` — Física, Colliders, Parametrización e Instancias

Tanto `part` como `prefab` aceptan parámetros estáticos (`i32`, `f32`, `bool`, `str`, `color`, `vec3`) que se monomorfizan y deduplican en Capa 1 con coste cero en runtime. Además, `repeat i in a..b { ... }` permite generar cuadrículas, plataformas o muros declarativamente (en nivel superior o dentro de un `group`):

```vsd
part brick_mesh(col: color) = box(1.0, 1.0, 1.0) | mat(col, roughness=0.7)

prefab brick(col: color) {
  mesh: brick_mesh(col)
  body: static                     // static | dynamic(mass=...) | kinematic | decorative
  collider: box                    // auto | box | sphere | capsule | convex | trimesh
  destructible: true               // destruible por explode() con eliminación real de collider
  friction: 0.7
  restitution: 0.1
  tags: ["wall"]
}

entity box_1: brick("#d97706") at (4, 1.5, -8) rot (0, 15, 0)

repeat i in -3..4 {
  entity : brick("#e07a5f") at (i * 1.1, 0.5, 0)
}

group level_2 {
  repeat x in 0..4 {
    entity : brick("#38bdf8") at (x * 2.0, 0.5, -6)
  }
}
```

- **Plataformas móviles cinemáticas (`body: kinematic` + `set_pos`):** transportan automáticamente y de forma determinista a jugadores y cuerpos dinámicos que estén apoyados encima sin deslizarse.
- **Decoración (`body: decorative`):** entidad puramente visual y opaca sin collider físico (coste cero en Rapier3D; sigue soportando `pos`, `rot`, `set_pos`, `set_rot`, `spawn`, `despawn` y `has_tag`).
- **Zonas sensoras (`trigger: true`):** no genera respuesta de colisión física, pero dispara `on_trigger(zone, other)`.
- **Bloques destruibles (`destructible: true`):** añade automáticamente la etiqueta `"destructible"` y permite que `explode(center, radius, force)` elimine tanto la entidad como su collider real en Rapier3D de inmediato.

### 4.4 `joint` — Articulaciones y Vehículos

```vsd
joint wheel_fl: wheel {
  chassis: car_body
  wheel: fl_wheel
  anchor: (-1.1, -0.25, -1.4)
  axis: (1, 0, 0)
  suspension_rest: 0.35
  stiffness: 28000.0
  damping: 3200.0
  steerable: true
  driven: true
}
```
Tipos de joint v0.1: `fixed`, `hinge`, `ball`, `slider`, `wheel`.

### 4.5 `player`, `light` y `camera`

```vsd
player hero {
  mode: fps                        // fps (viewmodel 3D + mirilla) | tps (cámara orbital) | side2d | topdown2d | vehicle(target=car_body)
  mesh: hero_ship                  // opcional: `part` visual personalizado para el jugador
  rig: character("tactical", weapon="rifle")
  crosshair: true                  // opcional: muestra retícula táctica (por defecto true en fps)
  spawn: (0, 1.2, 0)
  speed: 7.0
  jump: 6.8
  height: 1.8
  radius: 0.35
}

light gate_glow {
  at: (0, 8.5, -12)
  color: "#ec4899"
  intensity: 26.0
  radius: 32.0
}

camera overview {
  at: (18, 14, 18)
  look: (0, 1, 0)
  fov: 55
}

camera cam_follow {
  at: (0, 4, 10)
  look: (0, 1, 0)
  follow: hero                     // sigue a la entidad o jugador indicado
  offset: (0, 3.5, 8.0)            // desplazamiento personalizado respecto al objetivo
  smooth: 8.0                      // amortiguación suave en cliente Bevy
}

camera cam_2d {
  at: (0, 1.6, 22)
  look: (0, 1.6, 0)
  ortho: 12.0                      // proyección ortográfica (altura visible en metros)
  follow: hero
}
```
Las cámaras con nombre permiten al agente pedir capturas con `vsdbox render game.vsd --cam overview --at 120`, renderizadas con sombras direccionales, luces puntuales + reflejos emisivos, texturas PBR procedurales, texturas PNG, clima ambiental, bloom, diálogos/toasts y el HUD unificado (desactivable con `--no-hud`).

---

## 5. Estado, HUD Unificado y Lógica Reactiva

### 5.1 `state` y `hud` — Estado global observable y marcador unificado

```vsd
state {
  @hud score: i32 = 0
  @hud hp: i32 = 100
  @hud scorecard: list<i32, 9> = []
  @hud status: str = "playing"     // "playing" | "won" | "lost"
  gravity_flipped: bool = false
}

hud {
  bar hp label="Salud" max=100 color="#22c55e"
  text score label="Puntos" color="#38bdf8"
  table scorecard label="Tarjeta"
  banner status label="VICTORIA" when="won" color="#f59e0b"
}
```
El bloque opcional `hud { ... }` (widgets `bar`, `text`, `table`, `banner`) se dibuja de forma idéntica tanto en el cliente de escritorio Bevy (`vsdbox play`) como sobre los PNGs headless (`vsdbox render`, salvo `--no-hud`). Si se omite `hud { ... }`, ambos renderizadores generan automáticamente un panel con todos los campos marcados `@hud`.

### 5.2 Eventos del ciclo de vida

- `on_init { ... }` — Ejecutado una vez en el tick `0`.
- `on_tick(dt) { ... }` — Ejecutado cada tick fijo (`dt = 1.0 / tick_hz`).
- `on_input(inp) { ... }` — Recibe `inp.move: vec3`, `inp.look_yaw: f32`, `inp.look_pitch: f32` (radianes), `inp.jump: bool`, `inp.fire: bool`, `inp.use: bool`, `inp.alt: bool`.
  - `inp.move` son ejes de entrada, **no** ejes del mundo, cada uno en `[-1, 1]`: `x = +1` derecha (`D`), `z = +1` adelante (`W`). En `fps`/`tps` con `look_yaw = 0`, adelante es `-Z` del mundo: velocidad = `(move.x, _, -move.z) * speed`. En `topdown2d`, `z = +1` es arriba (`+Y`). Los `scenario` usan la misma convención que `vsdbox play`.
- `on_collide(a, b, impulse) { ... }` — Disparado al colisionar dos entidades con impulso escalar `impulse: f32`.
- `on_trigger(zone, other) { ... }` — Disparado cuando `other` entra/permanece en la zona sensora `zone`.

### 5.3 Funciones puras, listas acotadas y acciones físicas

**Bucles acotados (obligatorio para totalidad):**
```vsd
for i in 0..16 {
  // rango constante en tiempo de compilación
}

for e in state.enemies {
  // iteración acotada por la capacidad estática N de `list<T, N>`
}
```
No existe `while` sin cota; si se necesita iteración condicional se escribe `for _ in 0..MAX { if cond { break } }`.

**Listas acotadas en `state` (`list<T, N>`, DSL v0.2):**
Declaradas como `hazards: list<entity, 16> = []` (con `T` en `i32|f32|bool|str|entity|vec3` y `1 <= N <= 1024`).
- `.len() -> i32` — longitud actual.
- `.push(v) -> bool` — añade al final y devuelve `false` si ya alcanzó la capacidad `N`.
- `.get(i) -> T` / `.set(i, v)` / `.remove_swap(i)` — acceso/mutación verificada en tiempo de ejecución (`E_BOUNDS_EXCEEDED` si fuera de rango).
- `.clear()` — vacía la lista en $O(1)$.

**API estándar de host (`std`):**
- Física y transformaciones: `pos(e)`, `vel(e)`, `rot(e)` (Euler XYZ en grados), `set_pos(e, v)`, `set_vel(e, v)`, `set_rot(e, deg)`, `apply_force(e, f)`, `apply_impulse(e, imp)`, `set_gravity(v)`, `set_wheel_drive(joint, torque, steer_deg)`.
- Escena, grupos, destrucción y consultas espaciales: `spawn(prefab, at, rot) -> opt<entity>`, `despawn(e)`, `load_group(name)`, `unload_group(name)`, `unload_groups()`, `has_tag(e, "tag") -> bool`, `raycast(origin, dir, max_dist) -> opt<Hit>` (`h.entity`, `h.dist`, `h.point`, `h.normal`), `explode(center, radius, force) -> i32` (elimina bloques `destructible: true` y aplica impulso radial a cuerpos dinámicos), `count_in_radius(center, radius, tag) -> i32`, `find_in_radius(center, radius, tag) -> opt<entity>`.
- **Animación por esqueleto (`.glb`):** `import_glb` conserva `skins`, `JOINTS_0`/`WEIGHTS_0` y clips TRS (`LINEAR`/`STEP`; `CUBICSPLINE` se aproxima como lineal; sin morph targets). Es puramente visual: colisión, checks y `state_hash` usan la pose de reposo. Los clips `idle`/`walk`/`run` se eligen solos según la velocidad y `play_anim(ent, "clip")` reproduce cualquiera una vez (sin distinguir mayúsculas; `Armature|walk` vale como `walk`). El modelo debe mirar a `+Z`. Solo `at`/`rot`/`scale` conservan el esqueleto; el cliente admite hasta 256 joints.
- IA determinista para NPCs: `has_los(from, to) -> bool` (comprueba línea de visión libre de obstáculos sólidos), `move_towards(e, target, speed)` (dirige a `e` hacia `target` preservando gravedad y orientando su rig) y `steer_avoid(e, target, speed[, avoid_dist=2.2])` (esquiva obstáculos determinísticamente con rayos sensores en 3D XZ o 2D XY).
- Matemáticas deterministas (`libm`) y casts: `f32(x)`, `i32(x)`, `sin(rad)`, `cos(rad)`, `atan2(y, x)`, `sqrt(x)`, `floor(x)`, `ceil(x)`, `clamp(x, lo, hi)`, `abs(x)`, `min(a, b)`, `max(a, b)`, `dot(a, b)` / `a.dot(b)`, `cross(a, b)` / `a.cross(b)`, `dist(a, b)` / `a.dist(b)`, `rand_f32() -> f32`, `rand_range(a, b) -> f32`.

---

## 6. Contratos y Verificación (`requires`, `ensures`, `invariant`, `scenario`, `fuzz`)

Este es el núcleo diferenciador de `vsdbox`.

### 6.1 Contratos en funciones (`requires` / `ensures`)

```vsd
fn apply_damage(current: i32, dmg: i32) -> i32
  requires dmg >= 0 && current >= 0
  ensures result >= 0 && result <= current
{
  let next = current - dmg
  if next < 0 { 0 } else { next }
}
```
- **Capa 1 (Estática):** Verifica tipos de las cláusulas y que `requires`/`ensures` sean expresiones puras sin efectos secundarios.
- **Capa 2 (Dinámica):** El compilador inyecta checks al entrar y salir de la función en WASM. Si alguna llamada durante `scenario` o `fuzz` viola un contrato, la simulación se detiene y reporta la línea exacta, los argumentos y el tick.

### 6.2 Invariantes globales (`invariant`)

Se evalúan **automáticamente al final de cada tick** durante `vsdbox verify`:

```vsd
invariant score_non_negative {
  state.score >= 0
}

invariant player_inside_world {
  let p = pos(hero)
  p.y > -10.0 && p.y < 100.0
}
```
Además, el motor incluye **3 invariantes implícitas siempre activas**:
1. `no_nan_transforms`: ninguna entidad tiene posición/rotación/velocidad `NaN` o `Inf`.
2. `within_fuel_budget`: ningún tick excede `world.fuel_per_tick`.
3. `no_initial_penetration`: al finalizar `on_init`, ningún cuerpo dinámico penetra más de `0.05 m` en otro sólido.

### 6.3 Escenarios deterministas (`scenario`) y Fuzzing (`fuzz`)

```vsd
scenario win_by_driving {
  seed: 42
  ticks: 480
  inputs: [
    at 0..360 => { move: (0, 0, 1) }          // acelerar hacia adelante
  ]
  expect: [
    within 480 => state.status == "won",
    always => vel(car_body).len() < 80.0,
    no_tunneling(car_body)
  ]
  capture: [
    at 180 cam overview -> "mid_jump.png",
    at 400 cam overview -> "finish.png"
  ]
}

fuzz stability_check {
  runs: 15
  ticks: 300
  actions: ["move", "jump", "use", "fire"]
  expect: [
    always => all_invariants_hold
  ]
}
```

---

## 7. ABI WASM Determinista (`vsdbox-abi-v1`)

El compilador `vsdbox-dsl` traduce el código lógico y los contratos a un módulo WebAssembly estándar con:
- **Memoria lineal acotada:** máximo 16 MiB por defecto (configurable).
- **Exports requeridos del módulo guest:**
  - `vsd_init() -> i32`
  - `vsd_tick(dt_ms: i32) -> i32`
  - `vsd_input(ptr: i32) -> i32`
  - `vsd_collide(a: u32, b: u32, impulse: f32) -> i32`
  - `vsd_trigger(zone: u32, other: u32) -> i32`
  - `vsd_check_invariants() -> i32` (devuelve `0` si OK o el ID del invariante violado)
- **Imports del host (`env`):** funciones puras/deterministas de consulta y comandos encolados (los comandos de spawn/fuerzas se aplican en orden canónico al cierre del tick).
- **Fuel metering:** `Wasmtime` recarga `world.fuel_per_tick` antes de cada callback; si llega a 0, el tick aborta con error `E_FUEL_EXCEEDED`.

---

## 8. Formato de Diagnósticos JSON (Feedback para Agentes)

La salida de `vsdbox verify game.vsd --json` es compacta y estructurada para que un agente pueda autocorregirse en 1–2 iteraciones:

```json
{
  "verdict": "FAIL",
  "compile_ms": 14,
  "sim_ms": 182,
  "geometry": [
    { "part": "chassis", "wt": "ok", "vol": 4.12, "bbox": [[-1.1,-0.25,-2.1], [1.1,0.25,2.1]] },
    { "part": "ramp", "wt": "ok", "warnings": ["gap 0.014m between 'ramp' and 'ground'; lower ramp by 0.014m"] }
  ],
  "scenarios": [
    {
      "name": "win_by_driving",
      "status": "FAIL",
      "tick": 243,
      "seed": 42,
      "error": {
        "code": "E_INVARIANT_FAILED",
        "invariant": "player_inside_world",
        "file": "01_physics_car.vsd",
        "line": 88,
        "details": "pos(car_body).y = -10.42 (< -10.0) after exiting ramp at speed 19.3 m/s",
        "fix_hint": "Increase ramp angle or move goal_platform closer on -Z axis (current gap: 14.0m)"
      }
    }
  ],
  "fuzz": { "runs": 15, "passed": 15, "max_fuel_used": 4120 }
}
```

---

## 9. Gramática Formal Resumida (EBNF v0.1)

```ebnf
Program      := TopDecl*
TopDecl      := WorldDecl | PartDecl | PrefabDecl | EntityDecl | JointDecl
              | PlayerDecl | CameraDecl | StateDecl | EnumDecl | StructDecl
              | FnDecl | InvariantDecl | EventDecl | ScenarioDecl | FuzzDecl

PartDecl     := "part" Ident "=" PipeExpr
PipeExpr     := PrimExpr ( "|" PipeOp )*
PrimExpr     := Ident "(" ArgList? ")"
PipeOp       := Ident "(" ArgList? ")"

FnDecl       := "fn" Ident "(" ParamList? ")" ( "->" Type )?
                ( "requires" Expr )? ( "ensures" Expr )? Block

InvariantDecl:= "invariant" Ident Block
EventDecl    := ( "on_init" | "on_tick" "(" Ident ")" | "on_input" "(" Ident ")"
                | "on_collide" "(" Ident "," Ident "," Ident ")"
                | "on_trigger" "(" Ident "," Ident ")" ) Block

Stmt         := LetStmt | AssignStmt | IfStmt | ForStmt | ReturnStmt | BreakStmt | Expr
ForStmt      := "for" Ident "in" IntLit ".." IntLit Block
```
