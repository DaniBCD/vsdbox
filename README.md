# vsdbox

**Verifiable Sandbox (`vsdbox`)** es un motor sandbox 3D con física determinista y un **DSL unificado orientado a agentes de IA** (`.vsd`) para que agentes externos creen, verifiquen y desplieguen videojuegos y mods jugables por humanos.

Inspirado en la filosofía de verificación por contratos de **Rattle** (Anthropic) y el bucle ultrarrápido de modelado + checks geométricos de **`Bndrwe/bob`**, `vsdbox` cierra el hueco entre los agentes de código y los motores de videojuegos 3D:

- **Un único DSL unificado (`.vsd`)** que cabe en ~1.300 tokens de especificación (`vsdbox spec`): describe geometría 3D procedural (estilo *pipe-DSL*), materiales PBR, colliders, física continua, entidades, reglas de juego y contratos `requires`/`ensures`.
- **Verificación en 2 capas:**
  1. *Compilación estática (`vsdbox check`):* tipado estricto, ausencia de `null`/recursión/bucles sin cota, límites de *fuel*, y checks geométricos automáticos (sólidos cerrados `WT`, volumen, `bbox`, avisos de `gap` y exportación GLB 2.0).
  2. *Simulación headless determinista (`vsdbox verify`):* compila a **WebAssembly (`wasm32`)** real, lo ejecuta en un sandbox **Wasmtime** con *fuel metering* acoplado a **Rapier3D (`enhanced-determinism`)**, valida contratos `requires`/`ensures`/`invariant`, ejecuta `scenario` + `fuzz` deterministas y devuelve diagnósticos JSON compactos con hash de estado bit a bit.
- **Dev/Agent-first:** CLI + servidor **MCP** integrado (`vsdbox mcp`) + `skills/vsdbox/SKILL.md` listo para Claude Code, Codex, Cursor o cualquier agente con shell.

---

## Inicio rápido

Requisitos: Rust (`cargo`).

```bash
# 1. Leer la especificación ultracompacta (~1.3k tokens)
cargo run --bin vsdbox -- spec

# 2. Capa 1: análisis estático, checks geométricos y compilación a WASM (+ exportación GLB opcional)
cargo run --bin vsdbox -- check examples/01_physics_car.vsd --json

# 3. Capa 1 + Capa 2: verificación determinista headless (Rapier3D + Wasmtime + contratos + fuzz)
cargo run --bin vsdbox -- verify examples/01_physics_car.vsd
cargo run --bin vsdbox -- verify examples/02_gravity_puzzle.vsd
cargo run --bin vsdbox -- verify examples/03_arena_fps.vsd

# 4. Ejecutar toda la suite de tests (determinismo, contratos, fuel, totalidad)
cargo test --workspace

# 5. Arrancar el servidor MCP por stdio (para agentes externos)
cargo run --quiet --bin vsdbox -- mcp
```

---

## Arquitectura del Workspace (Fase 1)

| Crate / Directorio | Responsabilidad |
|---|---|
| [`crates/vsdbox-abi`](crates/vsdbox-abi) | Tipos compartidos, layout de memoria WASM (`vsdbox-abi-v1`), códigos de contrato y reportes JSON |
| [`crates/vsdbox-geom`](crates/vsdbox-geom) | Motor geométrico *pipe-DSL* (`box`, `cyl`, `sphere`, `cone`, `bevel`, `add`, `mirror`, `array`), checks `WT`/`vol`/`bbox`/`gap` y exportación GLB 2.0 |
| [`crates/vsdbox-dsl`](crates/vsdbox-dsl) | Lexer, parser recursivo, typechecker + checks de totalidad/pureza y compilador nativo a **WASM (`wasm-encoder`)** |
| [`crates/vsdbox-vm`](crates/vsdbox-vm) | Sandbox **Wasmtime** determinista con *fuel metering*, `cranelift_nan_canonicalization` y puente `HostWorld` |
| [`crates/vsdbox-sim`](crates/vsdbox-sim) | Simulador headless **Rapier3D (`enhanced-determinism`)** con suspensión de vehículos, controlador FPS, triggers/colisiones, `scenario`, `fuzz` y tests de integración |
| [`crates/vsdbox-cli`](crates/vsdbox-cli) | Binario `vsdbox` (`spec`, `check`, `verify`, `mcp`) |
| [`skills/vsdbox/SKILL.md`](skills/vsdbox/SKILL.md) | Skill lista para agentes externos |
| [`docs/feasibility-and-architecture.md`](docs/feasibility-and-architecture.md) | Estudio de viabilidad técnica/negocio, arquitectura completa y hoja de ruta |
| [`docs/dsl-spec.md`](docs/dsl-spec.md) | Especificación formal completa de `.vsd` v0.1 |
| [`spec/SPEC.md`](spec/SPEC.md) | Especificación compacta emitida por `vsdbox spec` |
| [`examples/`](examples/) | 3 micro-juegos de referencia verificados (`01_physics_car.vsd`, `02_gravity_puzzle.vsd`, `03_arena_fps.vsd`) |

---

## Estado del proyecto

- **Fase 0 — Especificación y arquitectura:** completada.
- **Fase 1 — Vertical Slice Headless:** completada (compilador `.vsd → WASM`, checks geométricos, simulador Rapier3D determinista, contratos, fuzzing, CLI, MCP y 3 micro-juegos verificados en verde).
- **Fase 2 — Próximo hito:** cliente Desktop nativo en Bevy con *hot-reload* (`vsdbox play`) y renders headless PNG (`vsdbox render`) para inspección visual multimodal.
