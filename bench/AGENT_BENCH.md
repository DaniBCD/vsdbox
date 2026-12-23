# `vsdbox` Public AI Agent Benchmark Protocol (v0.1)

Este benchmark evalúa la capacidad de agentes de código externos (**Claude Code, Codex, Cursor, Gemini CLI, etc.**) para construir **videojuegos 3D físicos completos, verificables y jugables** desde cero usando únicamente:
1. `vsdbox spec` (~1.300 tokens).
2. El bucle autónomo `vsdbox check` → `vsdbox verify` → `vsdbox render` → `vsdbox pack`.

---

## Las 5 Tareas Estandarizadas (`T1`–`T5`)

Cada agente recibe el mismo prompt base (*"Ejecuta `vsdbox spec`, construye un juego completo en `.vsd` que cumpla el requisito, verifica con `vsdbox verify --json` e inspecciona visualmente con `vsdbox render` hasta que todo pase"*) más una de estas 5 especificaciones:

| ID | Género | Requisito funcional mínimo |
|---|---|---|
| **T1** | Vehículo / Stunts | Vehículo de 4 ruedas con suspensión, rampa inclinada, plataforma de aterrizaje con zona de meta (`trigger`), `fn` con `requires`/`ensures`, `invariant`, `scenario` ganador (`no_tunneling`) y `fuzz`. |
| **T2** | Puzzle de Gravedad | Habitación cerrada con caja física, placa de presión en el techo, tecla `use` para invertir gravedad, puerta cinemática que se abre al pulsar la placa y `scenario` que pruebe que el nivel es resoluble. |
| **T3** | Arena FPS | Jugador en 1ª persona, 3 drones objetivo, disparo físico (`fire`) con *cooldown* y gravedad, destrucción por `on_collide` con puntuación en `@hud`, `invariant` de consistencia y `fuzz`. |
| **T4** | Parkour 3D | 3 plataformas a distinta altura, *bounce pad* por trigger que impulsa al jugador, respawn seguro si cae al vacío, `invariant` de límites y `scenario` completando el recorrido. |
| **T5** | Demolición Física | Torre apilada de al menos 6 cuerpos rígidos dinámicos, proyectil pesado disparable con `fire`, contador de piezas derrumbadas en `@hud`, `scenario` derribando >=4 piezas y `fuzz`. |

---

## Rúbrica Automática (`bench/eval_agent.py` — 100 puntos)

Cualquier archivo `.vsd` generado por un agente se evalúa mecánicamente con:

```bash
python3 bench/eval_agent.py submission.vsd
```

| Criterio | Puntos | Qué comprueba |
|---|---:|---|
| **Capa 1: Compilación + Geometría** | 20 | `vsdbox check --json` en `PASS` y 0 piezas con `wt != "ok"` |
| **Capa 2: Verificación Headless** | 35 | `vsdbox verify --json` en `PASS` con al menos 1 `scenario` ganador |
| **Determinismo bit a bit** | 15 | Dos ejecuciones independientes producen exactamente el mismo `state_hash` |
| **Cobertura de Contratos** | 15 | Incluye `requires`/`ensures` (5), `invariant` (5) y `fuzz` (5) |
| **Render PNG + Empaquetado `.vsdpkg`** | 15 | `vsdbox render` genera PNG válido (7) y `vsdbox pack` genera `.vsdpkg` verificado (8) |

Además del puntaje automático (0–100), para el leaderboard público se registran:
- **Iteraciones del bucle agéntico** hasta el primer `PASS`.
- **Tiempo total de reloj (segundos)** y **tokens totales consumidos**.
- **Inspección visual** de las capturas PNG generadas.
