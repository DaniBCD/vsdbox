# vsdbox

**Verifiable Sandbox (`vsdbox`)** es un motor sandbox 3D con física determinista y un **DSL unificado orientado a agentes de IA** (`.vsd`) para que agentes externos creen, verifiquen, inspeccionen visualmente y empaqueten videojuegos y mods jugables por humanos.

Inspirado en la filosofía de verificación por contratos de **Rattle** (Anthropic) y el bucle ultrarrápido de modelado + checks geométricos de **`Bndrwe/bob`**, `vsdbox` cierra el hueco entre los agentes de código y los motores de videojuegos 3D:

- **Un único DSL unificado (`.vsd`)** que cabe en ~1.300 tokens (`vsdbox spec`): geometría 3D procedural (*pipe-DSL*), materiales PBR, colliders, física continua, entidades, cámaras, reglas reactivas y contratos `requires`/`ensures`.
- **Verificación en 2 capas + Inspección visual sin GPU:**
  1. *Compilación estática (`vsdbox check`):* `< 1 ms` — tipado estricto, ausencia de `null`/recursión/bucles sin cota, límites de *fuel*, checks geométricos (`WT`, `vol`, `bbox`, `gap`) y exportación GLB 2.0.
  2. *Simulación headless determinista (`vsdbox verify`):* **235x–439x tiempo real** (hasta **26.355 ticks/s**) en **Rapier3D (`enhanced-determinism`) + Wasmtime**, validando contratos, `scenario` y `fuzz` con hash de estado bit a bit.
  3. *Renders headless en CPU (`vsdbox render`):* PNG 800×450 en **~65 ms** sin GPU/Vulkan/X11.
- **Cartuchos verificados `.vsdpkg` (`vsdbox pack` / `vsdbox inspect`):** empaqueta WASM + GLB + escena + certificado de verificación e integridad en ~15–36 KB, jugables directamente sin compilador.
- **Cliente Desktop nativo en Bevy 0.20 (`vsdbox play --watch`):** ventana PBR nativa con *hot-reload*, cámaras FPS/TPS/vehículo y HUD en vivo.
- **Dev/Agent-first:** instalador de una línea, servidor **MCP** (`vsdbox mcp`) y `skills/vsdbox/SKILL.md`.

---

## Instalación rápida (1 línea)

**Linux / macOS:**
```sh
curl -fsSL https://raw.githubusercontent.com/DaniBCD/vsdbox/main/tools/install.sh | sh
```

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/DaniBCD/vsdbox/main/tools/install.ps1 | iex
```

El instalador descarga el binario precompilado (o compila con `cargo` como fallback), instala `skills/vsdbox/SKILL.md` para agentes externos e imprime la configuración JSON de MCP lista para copiar.

---

## Benchmarks reales (`--release`)

Resultados reproducibles (`python3 bench/run_bench.py`, mediana de 3 corridas en `Linux x86_64`, ver [`bench/RESULTS.md`](bench/RESULTS.md)):

| Micro-juego | Líneas | Partes (WT) | WASM | `.vsdpkg` | Compilación | Sim Headless | Ticks totales | Velocidad (60 Hz) | Render 800×450 PNG | Determinista |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|:---:|
| [`01_physics_car`](examples/01_physics_car.vsd) | 145 | 6/6 | 1001 B | 19.9 KB | <1 ms | 107 ms | 2820 | **439.3x** (26.3k t/s) | 66.7 ms | Sí |
| [`02_gravity_puzzle`](examples/02_gravity_puzzle.vsd) | 124 | 6/6 | 1180 B | 15.0 KB | <1 ms | 16 ms | 360 | **375.0x** (22.5k t/s) | 62.4 ms | Sí |
| [`03_arena_fps`](examples/03_arena_fps.vsd) | 131 | 4/4 | 1079 B | 36.4 KB | <1 ms | 107 ms | 1920 | **299.1x** (17.9k t/s) | 64.1 ms | Sí |
| [`04_platformer_parkour`](examples/04_platformer_parkour.vsd) | 112 | 5/5 | 1111 B | 16.0 KB | <1 ms | 94 ms | 2240 | **397.2x** (23.8k t/s) | 62.7 ms | Sí |
| [`05_demolition_bowling`](examples/05_demolition_bowling.vsd) | 126 | 5/5 | 1282 B | 30.5 KB | <1 ms | 119 ms | 1680 | **235.3x** (14.1k t/s) | 64.9 ms | Sí |

Para evaluar entregas de agentes externos sobre las 5 tareas estandarizadas (rúbrica automática de 100 puntos), consulta [`bench/AGENT_BENCH.md`](bench/AGENT_BENCH.md) y ejecuta:
```bash
python3 bench/eval_agent.py path/to/agent_submission.vsd
```

---

## Uso desde código fuente

```bash
# 1. Leer la especificación compacta (~1.3k tokens)
cargo run --bin vsdbox -- spec

# 2. Verificar un modo y capturar PNGs headless
cargo run --bin vsdbox -- verify examples/01_physics_car.vsd --capture-dir out/

# 3. Empaquetar como cartucho verificado .vsdpkg e inspeccionarlo
cargo run --bin vsdbox -- pack examples/01_physics_car.vsd --out out/car.vsdpkg
cargo run --bin vsdbox -- inspect out/car.vsdpkg

# 4. Jugar (.vsd con hot-reload o .vsdpkg precompilado) en el cliente Desktop Bevy
cargo build --bin vsdbox-client
cargo run --bin vsdbox -- play examples/01_physics_car.vsd --watch
cargo run --bin vsdbox -- play out/car.vsdpkg

# 5. Ejecutar toda la suite de tests
cargo test --workspace --exclude vsdbox-client

# 6. Arrancar el servidor MCP por stdio
cargo run --quiet --bin vsdbox -- mcp
```

---

## Arquitectura del Workspace (8 Crates)

| Crate / Directorio | Responsabilidad |
|---|---|
| [`crates/vsdbox-abi`](crates/vsdbox-abi) | ABI determinista (`vsdbox-abi-v1`), layout de memoria WASM y reportes JSON |
| [`crates/vsdbox-geom`](crates/vsdbox-geom) | Motor geométrico *pipe-DSL*, checks `WT`/`vol`/`bbox`/`gap` y exportación GLB 2.0 |
| [`crates/vsdbox-dsl`](crates/vsdbox-dsl) | Lexer, parser, analizador estático, compilador **WASM** y empaquetador **`.vsdpkg`** |
| [`crates/vsdbox-vm`](crates/vsdbox-vm) | Sandbox **Wasmtime** con *fuel metering* y `cranelift_nan_canonicalization` |
| [`crates/vsdbox-sim`](crates/vsdbox-sim) | Simulador headless **Rapier3D (`enhanced-determinism`)**, `LiveSession`, `scenario` y `fuzz` |
| [`crates/vsdbox-render`](crates/vsdbox-render) | Rasterizador 3D PBR determinista en CPU (cero GPU) -> PNG |
| [`crates/vsdbox-client`](crates/vsdbox-client) | Cliente Desktop nativo en **Bevy 0.20** (`.vsd` con *hot-reload* + `.vsdpkg`) |
| [`crates/vsdbox-cli`](crates/vsdbox-cli) | Binario `vsdbox` (`spec`, `check`, `verify`, `render`, `pack`, `inspect`, `play`, `mcp`) |
| [`tools/`](tools/) & [`bench/`](bench/) | Instaladores `install.sh`/`install.ps1`, benchmark de motor y evaluador de agentes |
| [`docs/`](docs/) & [`spec/SPEC.md`](spec/SPEC.md) | Estudio de viabilidad, arquitectura, especificación `.vsd` v0.1 y spec compacta |
