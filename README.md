# vsdbox

**Verifiable Sandbox (`vsdbox`)** es un motor sandbox 3D con física determinista y un **DSL unificado orientado a agentes de IA** (`.vsd`) para que agentes externos creen, verifiquen y desplieguen videojuegos y mods jugables por humanos.

Inspirado en la filosofía de verificación por contratos de **Rattle** (Anthropic) y el bucle ultrarrápido de modelado + checks geométricos de **`Bndrwe/bob`**, `vsdbox` cierra el hueco entre los agentes de código y los motores de videojuegos 3D:

- **Un único DSL unificado (`.vsd`)** que cabe en ~1.500 tokens de especificación (`vsdbox spec`): describe geometría 3D procedural (estilo *pipe-DSL*), materiales, colliders, física continua, entidades, reglas de juego y contratos `requires`/`ensures`.
- **Verificación en 2 capas:**
  1. *Compilación estática:* tipado estricto, ausencia de `null`/panics, límites de recursos (*fuel*), y checks geométricos automáticos (sólidos cerrados, huecos, solapamientos, proporciones de colliders).
  2. *Simulación headless determinista:* compila a **WASM determinista** y ejecuta miles de ticks en milisegundos con fuzzing de inputs, validando contratos e invariantes y devolviendo diagnósticos JSON compactos (más renders headless PNG bajo demanda para agentes multimodales).
- **Motor Desktop nativo en Rust:** construido sobre **Bevy + Rapier3D determinista + Wasmtime**, con visión Desktop primero (Windows/Mac/Linux) y exportación Web (WASM/WebGPU) a medio plazo.
- **Dev/Agent-first:** diseñado para integrarse por CLI y servidor **MCP** con Claude Code, Codex, Cursor o cualquier agente con shell.

---

## Estructura del repositorio

- [`docs/feasibility-and-architecture.md`](docs/feasibility-and-architecture.md) — Estudio de viabilidad técnica y de negocio, análisis crítico de `Bob`/Rattle, arquitectura de crates en Rust, modelo open-core y hoja de ruta MVP.
- [`docs/dsl-spec.md`](docs/dsl-spec.md) — Especificación completa del lenguaje unificado `vsdbox` (`.vsd`) v0.1: tipos, geometría *pipe-DSL*, física, lógica reactiva, contratos `requires`/`ensures`, escenarios headless, ABI WASM, diagnósticos JSON y gramática EBNF.
- [`spec/SPEC.md`](spec/SPEC.md) — Especificación ultracompacta (~1.500 tokens) diseñada para inyectarse directamente en el contexto de agentes de IA (`vsdbox spec`).
- [`examples/`](examples/) — Micro-juegos de referencia escritos en `.vsd` que validan la expresividad del DSL en 3 géneros distintos:
  - [`01_physics_car.vsd`](examples/01_physics_car.vsd) — Vehículo físico con ruedas/suspensiones, rampa y circuito verificable.
  - [`02_gravity_puzzle.vsd`](examples/02_gravity_puzzle.vsd) — Puzzle físico 3D con gravedad conmutable, placas de presión y puerta lógica.
  - [`03_arena_fps.vsd`](examples/03_arena_fps.vsd) — Arena en primera persona con proyectiles físicos, enemigos móviles y condición de victoria.

---

## Estado del proyecto

**Fase 0 (Diseño y Especificación).** El repositorio contiene actualmente el estudio de viabilidad, la arquitectura objetivo y la especificación v0.1 del lenguaje `.vsd` como base para implementar el *Vertical Slice Headless* (Fase 1).
