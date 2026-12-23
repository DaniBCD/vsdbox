# Estudio de Viabilidad y Documento de Arquitectura — `vsdbox`

> **Versión:** 0.1 (Fase 0 — Diseño y Validación)  
> **Fecha:** Diciembre 2026  
> **Estado:** Propuesta arquitectónica y plan de viabilidad MVP

---

## 1. Resumen Ejecutivo y Tesis de Producto

**`vsdbox`** es una plataforma sandbox 3D de física libre (en la línea conceptual de *Garry's Mod* y *Roblox*) diseñada desde el primer día para que **agentes de IA externos** sean los desarrolladores principales de los modos de juego, mapas, props y reglas, mientras los **humanos juegan, comparten y dirigen**.

### La tesis central
Los motores de videojuegos actuales (Unity, Unreal, Godot, Roblox Studio) se diseñaron para humanos frente a editores visuales:
- Tienen APIs enormes, estado mutable oculto en escenas binarias/GUI y tiempos de arranque lentos.
- Carecen de verificación mecánica rápida: un agente que escribe un script de juego no puede saber en milisegundos si un puente flota 5 cm sobre el suelo, si un coche atraviesa una pared (*tunneling*) o si un nivel tiene un *softlock*.

El lanzamiento de **Rattle** (Anthropic, dic. 2026) y el rápido éxito de **`Bndrwe/bob`** (>3.4k estrellas en días) validan una nueva categoría de herramientas: **runtimes y DSLs compactos pensados para el bucle autónomo de un agente** (*escribir → verificar mecánicamente en milisegundos → leer diagnóstico compacto → corregir*).

**`vsdbox` lleva ese paradigma al videojuego sandbox 3D interactivo:**
1. Un **DSL unificado (`.vsd`)** que integra modelado 3D procedural (*pipe-DSL* estilo `bob`), física continua, entidades, reglas reactivas y contratos `requires`/`ensures`.
2. Un **compilador a WASM determinista** + **simulador headless ultrarrápido** en Rust (`Bevy` + `Rapier3D` + `Wasmtime`) que verifica geometría, invariantes y jugabilidad en segundos.
3. Un **cliente Desktop nativo** (con futuro soporte WebGPU/WASM) para que cualquier humano juegue a los mundos verificados con *hot-reload*.

---

## 2. Análisis de Mercado y Posicionamiento

| Plataforma / Herramienta | Fuerte en | Debilidad frente a agentes de IA |
|---|---|---|
| **Roblox / Garry's Mod / s&box** | Ecosistema masivo, multijugador, física libre | Diseñados para GUI humana; sin simulación headless determinista, sin verificación de contratos ni generación geométrica nativa en texto |
| **Unity / Unreal / Godot** | Gráficos AAA, tooling maduro | Binarios pesados, cold-start lento, APIs de cientos de miles de tokens, difícil sandboxing determinista para mods no confiables |
| **`Bndrwe/bob` (Sculta-Pipe)** | Modelado 3D procedural ultrarrápido con checks geométricos para agentes | Solo geometría/render estático y animaciones; no es un motor de juegos interactivo ni tiene física/lógica; compilado en Rattle (solo Linux x86-64) |
| **`vsdbox` (esta propuesta)** | **DSL unificado 3D + física + lógica + contratos**, simulación headless determinista, feedback JSON + renders, multiplataforma en Rust | Plataforma nueva (requiere tracción open-core y demostrar 3–5 micro-juegos convincentes desde el día 1) |

---

## 3. Estudio de Viabilidad Técnica

### 3.1 Decisión crítica: `Bndrwe/bob` y Rattle vs. Implementación nativa en Rust

Durante el análisis de viabilidad surgió una tensión técnica crucial que conviene dejar resuelta por diseño:
- **`Bndrwe/bob`** (licencia MIT) es una referencia brillante: su *pipe-DSL* cabe en ~1.000 tokens y sus checks (`WT=ok`, `gap`, `vol`, `bbox`) permiten a los agentes corregir errores espaciales sin ver la imagen.
- **Sin embargo, `bob` está escrito en Rattle**, que Anthropic publicó como *research preview* sin mantenimiento, sin auditoría de seguridad y **exclusivo para Linux x86-64** (obligando a Docker/QEMU en macOS y WSL en Windows).

**Veredicto de viabilidad:**
- **NO** debemos construir el núcleo comercial multiplataforma (Windows/Mac/Linux + futuro Web) sobre el compilador Rattle ni forkeando el binario x86-64 de `bob`.
- **SÍ** debemos **adoptar y extender el paradigma *pipe-DSL* de `bob`** dentro de nuestro propio compilador en **Rust**, implementando un núcleo geométrico portable (`vsdbox-geom`) sobre crates de Rust (primitivas paramétricas, CSG/booleanos con `csgrs`/`parry3d`, análisis de *watertightness*, `bbox`, `gap` y generación automática de colliders convexos).
- **Puente opcional:** En entornos Linux/CI donde `bob` esté disponible, `vsdbox` puede soportar `import_bob("archivo.pipe")` como adaptador opcional de assets GLB de alta fidelidad (incluyendo *path tracing* y *rigging* avanzado de Bob) sin acoplar el runtime principal a Rattle.

### 3.2 Stack técnico seleccionado (100% ecosistema Rust)

| Capa | Tecnología | Justificación de viabilidad |
|---|---|---|
| **Lenguaje del motor y compilador** | **Rust (stable)** | Un solo ecosistema para compilador DSL, geometría, simulador headless, sandbox WASM y cliente gráfico. Compila a Windows, macOS (ARM/x86), Linux y `wasm32` (Web). |
| **Motor 3D / ECS** | **Bevy** | Arquitectura ECS pura, ejecución **headless nativa** (`MinimalPlugins`), soporte multiplataforma y backend `wgpu` (Vulkan/Metal/DX12/WebGPU). |
| **Física 3D continua** | **Rapier3D** (o **Avian** sobre Parry) | `Rapier3D` soporta el feature **`enhanced-determinism`** (determinismo *cross-platform* activable en coma flotante), rigid bodies, vehículos/joints, raycasts y colliders compuestos. |
| **Sandbox de ejecución de mods** | **Wasmtime** | Aislamiento total de memoria, **fuel metering** (corta bucles infinitos o ticks costosos con precisión determinista), compilación JIT/AOT rapidísima y ABI limpia. |
| **Protocolo de agentes** | **CLI (`vsdbox`) + MCP Server (`rmcp` / JSON-RPC stdio)** | Cero fricción para Claude Code, Codex, Cursor y agentes en CI. |
| **Renders headless** | **Bevy offscreen `wgpu`** (con fallback software `llvmpipe`/CPU si no hay GPU) | Permite `vsdbox render` desde servidores/contenedores headless para que agentes multimodales inspeccionen el resultado visual. |

### 3.3 Viabilidad del Determinismo en Física 3D

El determinismo estricto en 3D continuo es notoriamente delicado por diferencias de redondeo IEEE-754 (FMA, orden de suma SIMD, funciones trascendentes `sin`/`cos`). Para garantizar que *lo que verifica el agente en headless sea idéntico a lo que juega el humano*:
1. **Fixed Timestep estricto:** La simulación avanza siempre a paso fijo (por defecto `dt = 1/60 s`), totalmente desacoplado de los FPS de renderizado.
2. **Aritmética determinista:** `Rapier3D` con `enhanced-determinism` + librería matemática determinista (`libm`) dentro del compilador/runtime WASM.
3. **PRNG con semilla explícita:** Ningún mod tiene acceso a reloj del sistema ni entropía del SO; toda aleatoriedad proviene de un `Rng(seed)` gestionado por el host (`ChaCha8`/`PCG32`).
4. **Orden canónico de entidades y eventos:** Los *callbacks* (`on_tick`, `on_collide`) se despachan siempre ordenados por `EntityId` creciente.

### 3.4 Verificación en 2 Capas (pragmática vs. demostración formal pesada)

Construir un asistente de pruebas formal completo tipo AnTT/Lean desde cero requeriría años-persona de investigación. En su lugar, `vsdbox` ofrece **el 90% del valor práctico para agentes con el 10% del coste** mediante 2 capas:

- **Capa 1 — Verificación Estática (en `vsdbox check` / compilación, <50 ms):**
  - Sistema de tipos estricto sin `null`, sin aritmética de punteros, listas con capacidad máxima acotada (`list<T, N>`).
  - Análisis de **totalidad / terminación**: todos los bucles tienen cota estática (`for i in 0..N`) o presupuesto de *fuel* garantizado; prohibida la recursión arbitraria.
  - **Checks geométricos y físicos estáticos** (inspirados en `bob`): detección de meshes no cerrados (*non-manifold*), piezas casi en contacto (*gap warnings*), colliders con masa cero o volumen degenerado, entidades generadas dentro de sólidos (*initial overlap*), y proporciones inválidas.
- **Capa 2 — Verificación Dinámica por Contratos y Fuzzing Headless (en `vsdbox verify`, <1–3 s):**
  - Los contratos `requires` (precondiciones), `ensures` (postcondiciones) e `invariant` (reglas globales que deben cumplirse en cada tick) se compilan como aserciones instrumentadas en el módulo WASM.
  - El simulador headless ejecuta los bloques `scenario` (secuencias de inputs deterministas) y un **fuzzer guiado de inputs** (movimiento, saltos, aceleración, disparos aleatorios reproducibles por semilla) a **500x–2000x tiempo real**.
  - Comprueba propiedades físicas y de jugabilidad: ausencia de `NaN`/explosiones físicas, ausencia de *tunneling*, alcanzabilidad de metas (`expect_reach`), no bloqueo de estado (*softlock*), y presupuesto de CPU (*fuel* por tick).
  - Si falla un contrato, devuelve el **tick exacto, la semilla, el estado relevante, la línea del `.vsd` y una sugerencia accionable**.

---

## 4. Arquitectura del Sistema

### 4.1 Diagrama de flujo del bucle agéntico

```mermaid
flowchart TD
    Agent["Agente Externo (Claude Code / Codex / Cursor)"] -->|1. Lee spec compacto| Spec["vsdbox spec (~1.5k tokens)"]
    Agent -->|2. Escribe / edita| File["game.vsd"]
    File -->|3. vsdbox verify --json| Compiler["vsdbox-dsl + vsdbox-geom"]
    
    subgraph Capa1["Capa 1: Compilación y Checks Estáticos (<50 ms)"]
        Compiler --> TypeCheck["Tipado estricto + Fuel/Totalidad"]
        Compiler --> GeomCheck["Checks geométricos (WT, gap, bbox, colliders)"]
        Compiler --> WasmGen["Generación de game.wasm + scene.glb"]
    end

    WasmGen -->|4. Si pasa Capa 1| Sim["vsdbox-sim (Bevy Headless + Rapier3D + Wasmtime)"]

    subgraph Capa2["Capa 2: Simulación Headless + Contratos (<2 s)"]
        Sim --> Scenarios["Escenarios deterministas + Fuzzing"]
        Sim --> Contracts["Evaluación de requires / ensures / invariant"]
        Sim --> Render["vsdbox-render (PNG offscreen opcional)"]
    end

    Contracts -->|5. JSON compacto de errores/métricas| Agent
    Render -->|5b. Imágenes de cámaras clave| Agent
    WasmGen -->|6. Verificado OK| Client["vsdbox-client (Bevy Desktop + Hot-Reload)"]
    Client --> Human["Jugador Humano"]
```

### 4.2 Estructura del Workspace Rust (Crates)

```text
vsdbox/
├── crates/
│   ├── vsdbox-dsl/       # Lexer, parser, AST, typechecker, análisis de totalidad, codegen WASM
│   ├── vsdbox-geom/      # Núcleo geométrico pipe-DSL (primitivas, CSG, checks WT/gap/bbox, GLB + colliders)
│   ├── vsdbox-abi/       # Tipos compartidos host <-> guest WASM (FFI estable y determinista)
│   ├── vsdbox-vm/        # Wrapper de Wasmtime con fuel metering, límites de memoria y trapping seguro
│   ├── vsdbox-sim/       # Simulador headless (Bevy MinimalPlugins + Rapier3D enhanced-determinism)
│   ├── vsdbox-render/    # Renderizador offscreen (PNG/cámaras) para inspección multimodal del agente
│   ├── vsdbox-client/    # Cliente Desktop nativo (Bevy completo, input humano, HUD mínimo, hot-reload)
│   ├── vsdbox-cli/       # Binario principal (`vsdbox spec|check|verify|render|play|pack`)
│   └── vsdbox-mcp/       # Servidor MCP (stdio/SSE) exponiendo herramientas de verificación en batch
├── spec/                 # SPEC.md (salida literal de `vsdbox spec`) y SKILL.md para agentes
├── examples/             # Micro-juegos de referencia verificados en CI
└── docs/                 # Documentación de arquitectura y especificación completa
```

### 4.3 Interfaz CLI y MCP (superficie del agente)

El agente opera con un conjunto mínimo de comandos pensados para minimizar latencia y consumo de tokens:

| Comando CLI / Tool MCP | Propósito | Salida |
|---|---|---|
| `vsdbox spec [topic]` | Imprime la gramática y contratos en ~1.500 tokens | Markdown ultracompacto |
| `vsdbox check <file.vsd> --json` | Ejecuta solo Capa 1 (sintaxis, tipos, geometría, colliders) | JSON con línea/col/fix + métricas geométricas |
| `vsdbox verify <file.vsd> --json` | Ejecuta Capa 1 + Capa 2 (escenarios, contratos, fuzzing headless) | JSON con veredicto `PASS/FAIL`, ticks, violaciones y métricas físicas |
| `vsdbox render <file.vsd> --cam <name> --at <tick> --out <img.png>` | Simula hasta `tick` y renderiza vista offscreen | PNG + metadatos de cámara |
| `vsdbox play <file.vsd> --watch` | Abre el cliente Desktop nativo con hot-reload | Ventana interactiva |
| `vsdbox pack <file.vsd> --out <game.vsdpkg>` | Empaqueta `.wasm` + geometría + manifiesto de pruebas verificadas | Paquete distribuible autocontenido |

---

## 5. Estrategia de Multijugador (Fase 2 — Preparado desde el Día 1)

Aunque el **MVP es 100% single-player** para eliminar costes de servidores y clavar el motor y el bucle agéntico, la arquitectura del MVP **ya respeta las restricciones necesarias para multijugador autoritativo**:
- **Separación estricta Simulación vs. Presentación:** El código `.vsd` nunca toca el renderizador ni la cámara directamente de forma no determinista; solo muta estado ECS/físico a través de la ABI determinista.
- **Input como stream puro:** Los controles entran como `InputFrame { player_id, tick, move, look, buttons }`. En single-player solo hay `player_id = 0`; en Fase 2 el servidor autoritativo recibe `InputFrame` de múltiples clientes y ejecuta exactamente el mismo `vsdbox-sim` + `game.wasm`.
- **Sandboxing multi-tenant listo:** Gracias a `Wasmtime` con límites de memoria y *fuel*, en Fase 2 un servidor cloud puede alojar docenas de salas con mods distintos de forma segura en un mismo nodo.

---

## 6. Viabilidad de Negocio, Modelo Open-Core y Financiación

### 6.1 Estrategia Open-Core (sin quemar capital en servidores al inicio)

| Capa | Licencia / Acceso | Objetivo estratégico |
|---|---|---|
| **Core Open-Source** (`vsdbox-dsl`, `vsdbox-geom`, `vsdbox-sim`, `vsdbox-cli`, `vsdbox-mcp`, cliente local) | **Apache-2.0 / MIT** | Adopción viral por desarrolladores y usuarios de agentes (objetivo tipo `bob`: miles de stars, contribuciones de la comunidad, decenas de micro-juegos compartidos en X/GitHub). Coste de infraestructura para el fundador: **~0 €**. |
| **Capa Comercial / Plataforma Cloud** (post-financiación) | **Propietaria / SaaS + Plataforma** | 1) **vsdbox Cloud Hosting:** servidores autoritativos multijugador bajo demanda (pago por uso / suscripción).<br>2) **Hub / Marketplace Web+Desktop:** jugar a cualquier `.vsdpkg` en 1 clic (WebGPU/WASM o Desktop) con reparto de ingresos (*revenue share*) para creadores.<br>3) **Enterprise / AI Eval:** clúster de verificación masiva y benchmarks de agentes creando entornos 3D. |

### 6.2 Señales de tracción clave para levantar Pre-Seed / Seed
Antes de pedir financiación, el proyecto open-core debe demostrar 3 pruebas concretas:
1. **Evidencia agéntica reproducible:** Un benchmark público donde agentes estándar (Claude Code, Codex, etc.) construyen y verifican **5+ géneros distintos** (vehículos, puzzles físicos, FPS arena, plataformas, física destructible) en menos de 10 minutos por juego sin intervención humana en el código.
2. **Tracción orgánica de comunidad:** Estrellas en GitHub, descargas del CLI/MCP y juegos publicados por terceros usando el hashtag/catálogo de `vsdbox`.
3. **Diferenciación técnica defendible:** El único motor 3D donde el bucle *build → check geométrico → simulación headless de 1.000 ticks → veredicto de contratos* tarda **< 2 segundos**.

---

## 7. Matriz de Riesgos y Mitigaciones

| Riesgo | Probabilidad | Impacto | Mitigación concreta |
|---|---|---|---|
| **Complejidad excesiva del DSL propio** (retraso de meses en el compilador) | Alta | Alto | Mantener v0.1 ultra-minimalista (sin genéricos, sin closures, sin herencia). Compilar a WASM mediante un IR plano simple (`wasm-encoder` en Rust). |
| **Bugs en operaciones CSG/booleanas 3D** (meshes rotos) | Media-Alta | Alto | En Fase 1, soportar primitivas + transformaciones + `join` + CSG básico sobre `csgrs`, con fallback de convex hull para colliders físicos. |
| **Juegos "técnicamente verificados" pero aburridos o visualmente pobres** | Media | Medio | Combinar checks estructurales con **renders headless** (`vsdbox render`) para crítica visual multimodal y materiales PBR procedurales con buenos defaults (iluminación/cielo estilo `photo()` de Bob). |
| **Divergencia de física entre máquinas** | Baja-Media | Medio | Activar `Rapier3D` `enhanced-determinism`, fijar timestep a 60 Hz y correr pruebas de hash de estado en CI (Linux x86 + macOS ARM). |
| **Falta de adopción por parte de agentes (alucinaciones de sintaxis)** | Media | Alto | `vsdbox spec` < 1.500 tokens, mensajes de error con línea/columna + `fix` sugerido (exactamente como `bob`), y un archivo `SKILL.md` optimizado incluido en el instalador. |

---

## 8. Hoja de Ruta Pragmática (MVP)

### Fase 0 — Especificación y Diseño (Actual — Semana 1)
- [x] Estudio de viabilidad y documento de arquitectura (`docs/feasibility-and-architecture.md`).
- [x] Especificación completa del DSL `.vsd` v0.1 (`docs/dsl-spec.md`) y guía compacta (`spec/SPEC.md`).
- [x] 3 micro-juegos de referencia escritos en `.vsd` (`examples/`) para validar la ergonomía del lenguaje antes de escribir el parser.

### Fase 1 — Vertical Slice Headless (Semanas 2–6)
- Workspace Rust con `vsdbox-dsl` (parser + typechecker + codegen WASM básico).
- `vsdbox-geom` con primitivas (`box`, `cyl`, `sphere`, `cone`), `bevel`/`cut`/`add` básicos, exportación GLB y checks (`WT`, `gap`, `bbox`).
- `vsdbox-sim` headless (Bevy + Rapier3D determinista + Wasmtime con fuel).
- Evaluación de `requires`/`ensures`/`invariant` y `scenario` con salida JSON.
- `vsdbox-cli` + `vsdbox-mcp` + `SKILL.md`.
- **Hito de salida:** Un agente externo consigue escribir y pasar `vsdbox verify` en los 3 ejemplos de `examples/` de forma autónoma.

### Fase 2 — Cliente Desktop + Renders Headless + Lanzamiento Open-Core (Semanas 7–12)
- `vsdbox-client` (Bevy nativo con iluminación PBR cuidada, skybox físico, cámara 1ª/3ª persona, HUD de variables de estado y hot-reload).
- `vsdbox-render` (capturas PNG headless desde cámaras definidas en `.vsd`).
- Suite de **5 micro-juegos** generados 100% por agentes + vídeos de demostración + benchmarks de tiempo/tokens.
- Publicación open-source v0.1 (GitHub, HN, Reddit, X) y recolección de tracción para ronda Pre-Seed.

### Fase 3 — Multijugador Autoritativo y Plataforma Cloud (Post-Financiación)
- Servidor autoritativo en `vsdbox-sim` + cliente con predicción/reconciliación.
- Exportación WebGPU/WASM para jugar desde un enlace sin descargas.
- Registro público de `.vsdpkg`, hosting gestionado y monetización para creadores.
