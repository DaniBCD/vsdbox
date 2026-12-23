# vsdbox

**Verifiable Sandbox (`vsdbox`)** es un motor sandbox 3D con física determinista y un **DSL unificado orientado a agentes de IA** (`.vsd`) para que agentes externos creen, verifiquen, inspeccionen visualmente y desplieguen videojuegos y mods jugables por humanos.

Inspirado en la filosofía de verificación por contratos de **Rattle** (Anthropic) y el bucle ultrarrápido de modelado + checks geométricos de **`Bndrwe/bob`**, `vsdbox` cierra el hueco entre los agentes de código y los motores de videojuegos 3D:

- **Un único DSL unificado (`.vsd`)** que cabe en ~1.300 tokens de especificación (`vsdbox spec`): describe geometría 3D procedural (estilo *pipe-DSL*), materiales PBR, colliders, física continua, entidades, reglas de juego, cámaras y contratos `requires`/`ensures`.
- **Verificación en 2 capas + Inspección visual headless:**
  1. *Compilación estática (`vsdbox check`):* tipado estricto, ausencia de `null`/recursión/bucles sin cota, límites de *fuel*, checks geométricos automáticos (sólidos cerrados `WT`, volumen, `bbox`, avisos de `gap`) y exportación GLB 2.0.
  2. *Simulación headless determinista (`vsdbox verify`):* compila a **WebAssembly (`wasm32`)** real, ejecuta en un sandbox **Wasmtime** con *fuel metering* acoplado a **Rapier3D (`enhanced-determinism`)**, valida contratos `requires`/`ensures`/`invariant`, corre `scenario` + `fuzz` deterministas y devuelve diagnósticos JSON con hash de estado bit a bit.
  3. *Renders headless sin GPU (`vsdbox render` / `verify --capture-dir`):* rasterizador 3D PBR determinista en CPU que genera capturas PNG desde cualquier cámara y tick para agentes multimodales (funciona en contenedores Linux y CI sin Vulkan ni GPU).
- **Cliente Desktop nativo en Bevy (`vsdbox play --watch`):** ventana 3D PBR nativa en Windows/macOS/Linux con *hot-reload* automático al guardar `.vsd`, múltiples modos de cámara (FPS, TPS, vehículo, cámaras de escena) y HUD en vivo de las variables `@hud`.
- **Dev/Agent-first:** CLI + servidor **MCP** integrado (`vsdbox mcp`: `vsdbox_spec`, `vsdbox_check`, `vsdbox_verify`, `vsdbox_render`) + `skills/vsdbox/SKILL.md`.

---

## Inicio rápido

Requisitos: Rust (`cargo`). En Linux para compilar el cliente Desktop (`vsdbox-client`), se necesita `libx11-dev` y `pkg-config`.

```bash
# 1. Leer la especificación ultracompacta (~1.3k tokens)
cargo run --bin vsdbox -- spec

# 2. Capa 1: análisis estático, checks geométricos y compilación a WASM (+ GLB opcional)
cargo run --bin vsdbox -- check examples/01_physics_car.vsd --json

# 3. Capa 1 + Capa 2: verificación determinista headless (+ capturas PNG de los escenarios)
cargo run --bin vsdbox -- verify examples/01_physics_car.vsd --capture-dir out/
cargo run --bin vsdbox -- verify examples/02_gravity_puzzle.vsd --capture-dir out/
cargo run --bin vsdbox -- verify examples/03_arena_fps.vsd --capture-dir out/
cargo run --bin vsdbox -- verify examples/04_platformer_parkour.vsd --capture-dir out/
cargo run --bin vsdbox -- verify examples/05_demolition_bowling.vsd --capture-dir out/

# 4. Render headless bajo demanda en cualquier tick y cámara (cero GPU)
cargo run --bin vsdbox -- render examples/05_demolition_bowling.vsd --cam demo_cam --at 60 --out out/impact.png

# 5. Jugar en el cliente Desktop nativo (Bevy 0.20) con hot-reload
cargo build --bin vsdbox-client
cargo run --bin vsdbox -- play examples/01_physics_car.vsd --watch

# 6. Ejecutar la suite completa de tests (determinismo bit a bit, contratos, fuel, totalidad)
cargo test --workspace --exclude vsdbox-client

# 7. Arrancar el servidor MCP por stdio (para agentes externos)
cargo run --quiet --bin vsdbox -- mcp
```

---

## 5 Micro-Juegos de Referencia Verificados (`examples/`)

| # | Archivo | Género | Qué valida |
|---|---|---|---|
| 1 | [`01_physics_car.vsd`](examples/01_physics_car.vsd) | Vehículos / Stunts | Suspensión raycast de 4 ruedas, tracción en rampa, salto verificable + 10 runs de fuzz |
| 2 | [`02_gravity_puzzle.vsd`](examples/02_gravity_puzzle.vsd) | Puzzle Físico 3D | Inversión dinámica de gravedad, placa de presión en el techo, puerta cinemática y prueba de resolubilidad |
| 3 | [`03_arena_fps.vsd`](examples/03_arena_fps.vsd) | Arena FPS | Controlador en 1ª persona, *spawn* de proyectiles físicos con caída balística y colisiones contra drones |
| 4 | [`04_platformer_parkour.vsd`](examples/04_platformer_parkour.vsd) | Plataformas 3D | Saltos sobre plataformas elevadas, *bounce pad* por trigger, respawn seguro e invariante de límites |
| 5 | [`05_demolition_bowling.vsd`](examples/05_demolition_bowling.vsd) | Destrucción Física | Torre apilada de 7 cuerpos rígidos dinámicos, bola de cañón pesada y contrato de derrumbe (`toppled >= 4`) |

---

## Arquitectura del Workspace (8 Crates)

| Crate / Directorio | Responsabilidad |
|---|---|
| [`crates/vsdbox-abi`](crates/vsdbox-abi) | Tipos compartidos, layout de memoria WASM (`vsdbox-abi-v1`), códigos de contrato y reportes JSON |
| [`crates/vsdbox-geom`](crates/vsdbox-geom) | Motor geométrico *pipe-DSL* (`box`, `cyl`, `sphere`, `cone`, `bevel`, `add`, `mirror`, `array`), checks `WT`/`vol`/`bbox`/`gap` y exportación GLB 2.0 |
| [`crates/vsdbox-dsl`](crates/vsdbox-dsl) | Lexer, parser recursivo, typechecker + checks de totalidad/pureza y compilador nativo a **WASM (`wasm-encoder`)** |
| [`crates/vsdbox-vm`](crates/vsdbox-vm) | Sandbox **Wasmtime** determinista con *fuel metering*, `cranelift_nan_canonicalization` y puente `HostWorld` |
| [`crates/vsdbox-sim`](crates/vsdbox-sim) | Simulador headless **Rapier3D (`enhanced-determinism`)**, `LiveSession`, `SceneSnapshot`, suspensión de vehículos, FPS, `scenario`, `fuzz` y tests de integración |
| [`crates/vsdbox-render`](crates/vsdbox-render) | Rasterizador 3D PBR determinista en CPU (cero GPU) con cielos procedurales, transparencias de triggers y exportación PNG |
| [`crates/vsdbox-client`](crates/vsdbox-client) | Cliente Desktop nativo en **Bevy 0.20** con renderizado PBR, cámaras FPS/TPS/vehículo/escena, HUD en vivo y *hot-reload* (`--watch`) |
| [`crates/vsdbox-cli`](crates/vsdbox-cli) | Binario `vsdbox` (`spec`, `check`, `verify`, `render`, `play`, `mcp`) |
| [`skills/vsdbox/SKILL.md`](skills/vsdbox/SKILL.md) | Skill lista para agentes externos |
| [`docs/`](docs/) & [`spec/SPEC.md`](spec/SPEC.md) | Estudio de viabilidad, arquitectura, especificación completa `.vsd` v0.1 y spec compacta |

---

## Estado del proyecto

- **Fase 0 — Especificación y arquitectura:** completada.
- **Fase 1 — Vertical Slice Headless:** completada (compilador `.vsd → WASM`, checks geométricos, simulador Rapier3D determinista, contratos, fuzzing, CLI y MCP).
- **Fase 2 — Cliente Desktop + Renders Headless + 5 Micro-juegos:** completada (`vsdbox-render` PNG sin GPU, `vsdbox-client` en Bevy 0.20 con *hot-reload*, herramienta MCP `vsdbox_render` y 5 géneros verificados).
- **Fase 3 — Próximo hito (post-tracción/financiación):** multijugador autoritativo sobre el mismo `vsdbox-sim`, exportación WebGPU/WASM y hub/marketplace de `.vsdpkg`.
