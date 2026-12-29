# vsdbox

**Verifiable Sandbox (`vsdbox`)** es un motor sandbox 3D con física determinista y un **DSL unificado orientado a agentes de IA** (`.vsd`) para que agentes externos creen, verifiquen, inspeccionen visualmente y empaqueten videojuegos y mods jugables por humanos.

Inspirado en la filosofía de verificación por contratos de **Rattle** (Anthropic) y el bucle ultrarrápido de modelado + checks geométricos de **`Bndrwe/bob`**, `vsdbox` cierra el hueco entre los agentes de código y los motores de videojuegos 3D:

- **Un único DSL unificado 3D y 2D (`.vsd` v0.2)** que cabe en ~1.900 tokens (`vsdbox spec`): geometría procedural 3D (*pipe-DSL* con `capsule`, `rounded_box`, CSG exacto `cut`/`intersect`, terreno orgánico `terrain(...)`, `smooth()`/`flat()`, `torus`, `extrude`, `revolve`, `tube` e importación de modelos externos **`import_glb("modelo.glb")`** en Rust puro), **texturas PNG externas y sprites 2D** (`sprite("hero.png", w, h)` y `mat(..., texture="img.png")` embebidos en `.vsdpkg`), **personajes articulados declarativos** (`rig: character(...)` con 6 miembros animados automáticamente al andar/correr/saltar + acciones `play_anim(...)`), **modo 2D nativo** (`space: "2d"`, `sky: "flat"`, primitivas `rect`/`circle`/`capsule2d`/`poly` + `layer(z)`, cámara ortográfica `ortho` + `follow`), **plataformas móviles cinemáticas con arrastre determinista**, **IA determinista para NPCs** (`has_los()`, `move_towards()`, `steer_avoid()`) y **barras de vida flotantes 3D** (`set_healthbar()`), `part`/`prefab` parametrizados, bucles declarativos `repeat` y `group`, bloques destruibles (`destructible: true` + `explode()`), multi-material PBR con **15 texturas procedurales con Normal Maps, Roughness/Metallic Maps y `clearcoat`**, clima y cielo dinámicos (`weather:`, `set_sky()`, `set_weather()`), VFX, animaciones declarativas (`anim:`, `trail:`), *game feel*, diálogos, toasts, SFX y música procedural (`vfx()`, `camera_shake()`, `floating_text()`, `hitstop()`, `sfx()`, `music()`, `dialogue()`, `toast()`), `body: decorative`, luces puntuales (`light`), HUD declarativo unificado (`hud { bar/text/table/banner }`), `raycast()`, listas acotadas (`list<T, N>`) y contratos `requires`/`ensures`/`invariant`.
- **Verificación en 2 capas + Inspección visual sin GPU:**
  1. *Compilación estática (`vsdbox check`):* `< 1–8 ms` — tipado estricto, pureza en invariantes, ausencia de `null`/recursión/bucles sin cota, límites de *fuel*, checks geométricos (`WT`, `vol`, `bbox`, `gap`) y exportación GLB 2.0 multi-material.
  2. *Simulación headless determinista (`vsdbox verify`):* **167x–500x tiempo real** (hasta **30.000 ticks/s**) en **Rapier3D (`enhanced-determinism`) + Wasmtime**, validando contratos, `scenario` y `fuzz` con hash de estado bit a bit.
  3. *Renders headless y clips GIF en CPU (`vsdbox render` / `vsdbox clip`):* PNGs y clips GIF89a animados (sin GPU ni ffmpeg) con personajes articulados animados, texturas PNG con *alpha cutout*, barras de vida 3D, clima ambiental, diálogos y toasts, normales suavizadas, bump mapping procedural, `clearcoat`, **SSAO**, sombras direccionales PCF, luces puntuales, reflejos Fresnel, VFX volumétricos, *bloom* emisivo y el **mismo HUD unificado** (`--no-hud` opcional).
- **Cartuchos verificados `.vsdpkg` (`vsdbox pack` / `vsdbox inspect`):** empaqueta WASM + GLB + escena + modelos importados + texturas PNG + certificado de verificación e integridad, jugables directamente sin compilador.
- **Desktop Launcher & Player nativo en Bevy 0.20 (`vsdbox play`):** pipeline PBR AAA (**HDR + ACES Filmic + Bloom + SSAO + FXAA + Skybox procedural + IBL filtrada en GPU + sombras en 4 cascadas + Normal/Roughness Maps + Clearcoat + texturas PNG y GLB con UVs/normales reales + personajes articulados animados + barras de vida flotantes 3D + viewmodel 3D y mirilla táctica FPS + cámara orbital TPS suave + partículas VFX/ondas expansivas/camera shake + música y SFX procedurales sin assets + diálogos/toasts + clima dinámico**), instalado en un paso junto a la CLI, con **portadas 3D reales** cacheadas en `~/.vsdbox/thumbs/`, **puntuaciones máximas persistentes** (`~/.vsdbox/scores.json` con insignias `BEST`), biblioteca persistente de juegos y mods (`~/.vsdbox/library.json`), creación de nuevos mundos, verificación/empaquetado in-app, HUD unificado, menú de pausa y *hot-reload* (`--watch`).
- **Dev/Agent-first:** instalador de una línea (instala `vsdbox` + `vsdbox-client` juntos), servidor **MCP** (`vsdbox mcp`, con `vsdbox_spec`, `vsdbox_check`, `vsdbox_verify`, `vsdbox_render` y `vsdbox_clip`) y `skills/vsdbox/SKILL.md`. Ver [`examples/07_cs_dust_tactical.vsd`](examples/07_cs_dust_tactical.vsd) y [`examples/10_emerald_valley_aaa.vsd`](examples/10_emerald_valley_aaa.vsd) como showcases completos.

---

## Instalación rápida (1 paso — CLI + Desktop Launcher)

**Linux / macOS:**
```sh
curl -fsSL https://raw.githubusercontent.com/DaniBCD/vsdbox/main/tools/install.sh | sh
```

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/DaniBCD/vsdbox/main/tools/install.ps1 | iex
```

El instalador descarga e instala **ambos binarios juntos (`vsdbox` + `vsdbox-client`)** desde GitHub Releases (o compila con `cargo` como fallback), instala `skills/vsdbox/SKILL.md` para agentes externos e imprime la configuración JSON de MCP. Tras instalar, basta ejecutar `vsdbox play` para abrir el Launcher.

---

## Cliente Desktop Launcher y Biblioteca de Mods

`vsdbox-client` es una aplicación de escritorio nativa (Bevy 0.20) que incluye una **biblioteca persistente de juegos y mods**, portadas 3D reales generadas automáticamente, insignias `BEST` de récord local, verificación/empaquetado integrado y reproductor 3D con *hot-reload*.

### Requisitos (si compilas desde código fuente en Linux)
En Ubuntu/Debian, instala las librerías de desarrollo de X11 antes de compilar `vsdbox-client`:
```bash
sudo apt-get install -y libx11-dev pkg-config
```

### Cómo arrancar el Launcher

**Desde el instalador oficial (1 paso):**
```bash
vsdbox play
```

**Tras compilar desde código fuente en release:**
```bash
# Compilar ambos binarios (CLI + Launcher Desktop)
cargo build --release --bin vsdbox --bin vsdbox-client

# Opción A: Abrir el Launcher (Biblioteca de juegos y mods)
./target/release/vsdbox play

# Opción B: Ejecutar el Launcher directamente
./target/release/vsdbox-client
```

**Desde código fuente en modo desarrollo:**
```bash
# Compila el cliente la primera vez
cargo build --bin vsdbox-client

# Abrir el Launcher
cargo run --bin vsdbox -- play
```

**Lanzar un juego o cartucho directamente (saltándose el menú inicial):**
```bash
# Jugar el shooter táctico estilo Counter-Strike con hot-reload al guardar
cargo run --bin vsdbox -- play examples/07_cs_dust_tactical.vsd --watch

# Jugar el endless runner cyberpunk
cargo run --bin vsdbox -- play examples/06_neon_horizon_endless.vsd --watch

# Jugar un cartucho verificado .vsdpkg
cargo run --bin vsdbox -- play out/car.vsdpkg
```
> Al abrir un archivo directamente desde CLI, también se añade automáticamente a tu biblioteca.

### Qué puedes hacer dentro del Launcher
- **Diseño limpio orientado a jugadores con portadas 3D reales y récords (`BEST`):** barra lateral de navegación (`My Library`, `+ Add Game`, `+ Create World`), banner destacado del juego seleccionado y cuadrícula visual de tarjetas con vistas previas 3D reales cacheadas en `~/.vsdbox/thumbs/`, mejores puntuaciones en `~/.vsdbox/scores.json` y botón **Play** directo.
- **Biblioteca persistente:** se guarda automáticamente en `~/.vsdbox/library.json` (Windows: `%USERPROFILE%\.vsdbox\library.json`). La primera vez auto-descubre los ejemplos de `examples/` y tus mundos en `~/.vsdbox/mods/`.
- **`+ Add Game`:** añade juegos detectados automáticamente en un clic, escanea `examples/` o indica la ruta a un `.vsd`, `.vsdpkg` o carpeta.
- **`+ Create World`:** crea un nuevo mundo 3D jugable dándole solo un nombre y lo añade listo para jugar.
- **`Developer Mode` (desactivado por defecto):** interruptor en la barra lateral que muestra herramientas avanzadas para creadores (ruta del archivo, métricas técnicas, botón **`Verify`** y **`Export .vsdpkg`**).

### Controles

**En el Launcher (Biblioteca):**

| Tecla / Acción | Función |
|---|---|
| Click o `←`/`→`/`↑`/`↓` | Seleccionar juego en la biblioteca |
| Botón `Play Now` / `Play` o `Enter` | Iniciar el juego |
| Barra lateral (`+ Add Game`, `+ Create World`) | Añadir juegos o crear un mundo nuevo |
| `ESC` | Cerrar modal abierto |

**Dentro del juego:**

| Tecla / Acción | Función |
|---|---|
| `WASD` / Flechas | Moverse |
| `Space` | Saltar |
| `F` o Clic Izquierdo | Disparar |
| Clic Derecho + Arrastrar (o `←`/`→` en FPS) | Apuntar (FPS) u orbitar cámara suave (TPS) |
| `E` | Usar / Interactuar / Desactivar C4 |
| `Q` | Acción alternativa / Cambiar de arma |
| `C` | Cambiar entre cámaras definidas en el `.vsd` |
| `R` | Reiniciar la partida |
| `M` | Silenciar / activar música y audio procedural (`music` / `sfx`) |
| `F12` | Guardar captura 1280×720 PNG en `~/.vsdbox/screenshots/` |
| `ESC` | Menú de pausa (`Resume`, `Restart`, `Switch Camera`, `Back to Library`, `Quit`) |

---

## Benchmarks reales (`--release`)

Resultados reproducibles (`python3 bench/run_bench.py`, mediana de 3 corridas en `Linux x86_64`, ver [`bench/RESULTS.md`](bench/RESULTS.md)):

| Micro-juego | Líneas | Partes (WT) | WASM | `.vsdpkg` | Compilación | Sim Headless | Ticks totales | Velocidad (60 Hz) | Render 800×450 PNG | Determinista |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|:---:|
| [`01_physics_car`](examples/01_physics_car.vsd) | 145 | 6/6 | 1118 B | 21.8 KB | 0.0 ms | 117.0 ms | 2820 | **401.7x** (24103 t/s) | 128.2 ms | Sí |
| [`02_gravity_puzzle`](examples/02_gravity_puzzle.vsd) | 124 | 6/6 | 1302 B | 16.6 KB | 0.0 ms | 12.0 ms | 360 | **500.0x** (30000 t/s) | 153.3 ms | Sí |
| [`03_arena_fps`](examples/03_arena_fps.vsd) | 131 | 4/4 | 1201 B | 38.6 KB | 0.0 ms | 98.0 ms | 1920 | **326.5x** (19592 t/s) | 151.4 ms | Sí |
| [`04_platformer_parkour`](examples/04_platformer_parkour.vsd) | 112 | 5/5 | 1228 B | 17.6 KB | 0.0 ms | 97.0 ms | 2240 | **384.9x** (23093 t/s) | 124.6 ms | Sí |
| [`05_demolition_bowling`](examples/05_demolition_bowling.vsd) | 126 | 5/5 | 1404 B | 32.7 KB | 0.0 ms | 118.0 ms | 1680 | **237.3x** (14237 t/s) | 143.2 ms | Sí |
| [`06_neon_horizon_endless`](examples/06_neon_horizon_endless.vsd) | 432 | 11/11 | 4537 B | 272.2 KB | 5.0 ms | 292.0 ms | 3180 | **181.5x** (10890 t/s) | 417.9 ms | Sí |
| [`07_cs_dust_tactical`](examples/07_cs_dust_tactical.vsd) | 548 | 14/14 | 6462 B | 161.4 KB | 8.0 ms | 281.0 ms | 2820 | **167.3x** (10036 t/s) | 416.6 ms | Sí |

[`08_costa_nueve`](examples/08_costa_nueve/) añade un campo de minigolf de nueve hoyos con reglas compartidas y un archivo por mapa. Su benchmark se puede ejecutar por separado con `python3 bench/run_bench.py --example 08_costa_nueve --output-dir /tmp/costa-nueve-bench`. La tabla de arriba conserva la medición anterior de los siete primeros juegos.

Para evaluar entregas de agentes externos sobre la rúbrica automática de 100 puntos, consulta [`bench/AGENT_BENCH.md`](bench/AGENT_BENCH.md) y ejecuta:
```bash
python3 bench/eval_agent.py path/to/agent_submission.vsd
```

---

## Uso CLI desde código fuente

```bash
# 1. Leer la especificación compacta (~1.8k tokens)
cargo run --bin vsdbox -- spec

# 2. Verificar un modo y capturar PNGs headless (sombras + SSAO + PBR + bloom sin GPU)
cargo run --bin vsdbox -- verify examples/10_emerald_valley_aaa.vsd --capture-dir out/

# 3. Grabar un clip animado GIF determinista (cero GPU, cero ffmpeg)
cargo run --release --bin vsdbox -- clip examples/10_emerald_valley_aaa.vsd --cam vista --from 0 --to 180 --fps 15 --out out/valley.gif

# 4. Empaquetar como cartucho verificado .vsdpkg e inspeccionarlo
cargo run --bin vsdbox -- pack examples/01_physics_car.vsd --out out/car.vsdpkg
cargo run --bin vsdbox -- inspect out/car.vsdpkg

# 5. Ejecutar toda la suite de tests
cargo test --workspace --exclude vsdbox-client
cargo test -p vsdbox-client

# 6. Arrancar el servidor MCP por stdio
cargo run --quiet --bin vsdbox -- mcp
```

---

## Arquitectura del Workspace (8 Crates)

| Crate / Directorio | Responsabilidad |
|---|---|
| [`crates/vsdbox-abi`](crates/vsdbox-abi) | ABI determinista (`vsdbox-abi-v1`), layout de memoria WASM y reportes JSON |
| [`crates/vsdbox-geom`](crates/vsdbox-geom) | Motor geométrico *pipe-DSL*, CSG exacto (`cut`/`intersect`), primitivas (`torus`, `extrude`, `revolve`, `tube`), multi-material, checks `WT`/`vol`/`bbox`/`gap` y exportación GLB 2.0 |
| [`crates/vsdbox-dsl`](crates/vsdbox-dsl) | Lexer, parser, analizador estático, compilador **WASM** (v0.2) y empaquetador **`.vsdpkg`** |
| [`crates/vsdbox-vm`](crates/vsdbox-vm) | Sandbox **Wasmtime** con *fuel metering*, `cranelift_nan_canonicalization` y `libm` determinista |
| [`crates/vsdbox-sim`](crates/vsdbox-sim) | Simulador headless **Rapier3D (`enhanced-determinism`)**, `raycast()`, `LiveSession`, `scenario` y `fuzz` |
| [`crates/vsdbox-render`](crates/vsdbox-render) | Rasterizador 3D PBR determinista en CPU (cero GPU): sombras PCF, luces puntuales, texturas triplanares y *bloom* -> PNG |
| [`crates/vsdbox-client`](crates/vsdbox-client) | Desktop Launcher, Biblioteca persistente de Mods y reproductor 3D nativo en **Bevy 0.20** |
| [`crates/vsdbox-cli`](crates/vsdbox-cli) | Binario `vsdbox` (`spec`, `check`, `verify`, `render`, `pack`, `inspect`, `play`, `mcp`) |
| [`tools/`](tools/) & [`bench/`](bench/) | Instaladores `install.sh`/`install.ps1`, benchmark de motor y evaluador de agentes |
| [`docs/`](docs/) & [`spec/SPEC.md`](spec/SPEC.md) | Estudio de viabilidad, arquitectura, especificación `.vsd` v0.2 y spec compacta |
