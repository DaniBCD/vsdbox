# ACERO — duelo nocturno

Tercera persona. Un santuario en una azotea, de noche, bajo la lluvia. Llegan
duelistas y luego el Señor de la Ceniza. Todo lo que pasa lo decides tú: dónde
te colocas, cuándo ruedas, cuándo paras y hacia dónde golpeas.

## Controles

| Tecla | Acción |
| --- | --- |
| WASD | moverte (el tajo va hacia donde te mueves) |
| clic | tajo (mantén para encadenar) |
| E | parada (ventana de 0,18 s; aturde al atacante y abre contraataque) |
| espacio | rodada (0,25 s de invulnerabilidad) |

La **guardia** se gasta al parar (12) y al rodar (18) y se recupera sola. Si te
quedas sin guardia, solo te queda la distancia.

## Enemigos

- **El bruto**: lento, telegrafía con un anillo rojo y "CARGA". No se para: se rodea.
- **Los gemelos**: espadas rápidas, telegrafían con "TAJO". Se paran.
- **Los tiradores**: se quedan atrás y disparan con línea de visión. Hay que cerrar.
- **El Señor de la Ceniza**: jefe en dos fases. A media vida cambia el clima, la
  música y el ritmo; su tajo oscuro llega más rápido.

## Estructura

```
main.vsd        mundo, jugador, HUD, oleadas, combate y escenarios de verificación
arena.vsd       geometría: torii, camino, pilares, neones, braseros, luces, cámaras
personajes.vsd  rigs articulados y prefabs de los cuatro arquetipos
combate.vsd     estado del duelo y constantes de combate
assets/         texturas PNG (piedra mojada, panel de neón, madera) y sprites (farol, estandarte)
```

## Verificación

```
vsdbox check main.vsd
vsdbox verify main.vsd
vsdbox render main.vsd --scenario campana --cam cam_hero --at 300
vsdbox clip main.vsd --scenario jefe_duelo --cam cam_hero --fps 10 --to 800
```

Escenarios: `parada_perfecta` (la ventana de parada registra y evita el golpe),
`tajo_mata` (el cono de tajo mata), `campana` (recorrido de tres oleadas sin
romper invariantes) y `jefe_duelo` (duelo contra el jefe sin morir).
