# Costa Nueve ⛳

Minigolf de nueve hoyos, par 19. Al embocar se anota el resultado y se carga el siguiente hoyo. El noveno termina con la tarjeta completa.

Desde la raíz del repositorio:

```sh
cargo build --release --bin vsdbox --bin vsdbox-client
./target/release/vsdbox play examples/08_costa_nueve/main.vsd --watch
./target/release/vsdbox verify examples/08_costa_nueve/main.vsd --capture-dir /tmp/costa-nueve-capturas
./target/release/vsdbox pack examples/08_costa_nueve/main.vsd --out Costa-Nueve.vsdpkg
```

- **A/D** apunta; **W/S** o **↑/↓** cambia la potencia; **F** o **clic izquierdo** golpea.
- **Q** repone la bola mientras rueda, con un golpe de penalización. El agua aplica esa penalización automáticamente.
- **C** cambia de cámara; **R** reinicia el recorrido; **Esc** pausa.
- La tarjeta muestra tres hoyos por fila. Un cero significa que aún no se ha embocado en ese hoyo.

`main.vsd` importa un archivo por hoyo desde `hoyos/`. `campo.vsd` reúne las piezas compartidas y `reglas.vsd` controla la física del golpe, las penalizaciones, las transiciones y la tarjeta. `pruebas.vsd` contiene el recorrido completo (14 golpes sin penalizaciones), un caso de agua y reposición, y entradas aleatorias para comprobar los invariantes. Son pruebas del motor sin ventana, no una partida manual de escritorio.

## Benchmark

```sh
cargo build --release --bin vsdbox
python3 bench/run_bench.py --example 08_costa_nueve --output-dir /tmp/costa-nueve-bench
```

Tres ejecuciones: 6.800 ticks del recorrido, 1.000 de agua y 4.200 de fuzz (10 × 420), 12.000 ticks verificados por ejecución. Se compara el hash final de cada escenario, se renderiza un PNG de la rampa y se empaqueta un único cartucho.
