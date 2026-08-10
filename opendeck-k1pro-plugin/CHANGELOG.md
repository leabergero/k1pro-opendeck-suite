# Changelog

All notable changes to this project will be documented in this file.

## [K1 Pro v9.16] - manifest 3.7.2

### 🐛 Bug Fix — write_data ya no puede colgar el plugin entero

Leandro reportó: cuando OpenDeck "se tilda" (perillas y animaciones dejan de responder),
reiniciar el proceso de OpenDeck no alcanza — hay que desenchufar físicamente el K1 Pro para
que vuelva a andar. Esto también pasaba con la versión anterior de OpenDeck (2.12.1), así
que no es del update a 2.14.0.

**Causa encontrada en `vendor-mirajazz/src/device.rs::write_data`**: el `write()` bloqueante
al hidraw corría *dentro* del `tokio::sync::Mutex` async que protege el file descriptor, sin
ningún timeout. Si el USB se cuelga a mitad de una escritura (foto o comando RGB), ese
`write()` puede no volver nunca — y como corre en un hilo worker de Tokio (no en el pool de
`spawn_blocking`) mientras sostiene el Mutex async, deja tanto ese hilo como el lock tomados
para siempre. Cualquier escritura futura (la próxima imagen, el próximo comando RGB, el
keepalive) se queda esperando ese mismo lock indefinidamente → el dispositivo entero deja de
responder, aunque el proceso siga "vivo" y el log del plugin no muestre ningún error (porque
nunca llega a loguear el error: se queda trabado antes).

**Fix**: el Mutex async ahora solo protege abrir/duplicar (`dup`) el fd — se suelta ANTES de
la escritura real. El `write()` corre en `spawn_blocking` envuelto en
`tokio::time::timeout(5s)`. Si no vuelve en 5 segundos, se invalida el fd (se reabre en el
próximo intento) y se sigue: el hilo bloqueado queda huérfano en el pool de `spawn_blocking`
(que tiene cientos de slots libres), pero el resto del plugin sigue respondiendo.

**Nota importante**: esto evita que UNA escritura colgada tumbe el plugin entero, pero si el
problema real es el puerto/cable USB físicamente atascado a nivel de kernel (no solo
nuestro proceso), puede que igual haga falta desenchufar para que el kernel vuelva a ver el
dispositivo — eso está fuera del alcance de lo que un plugin puede arreglar por software.
Falta validar en hardware si esto reduce o elimina la necesidad de desenchufar.

## [K1 Pro v9.15] - manifest 3.7.1

### ⏪ Revert — TradingView se separa a un plugin propio

- Se sacan las 5 acciones `tv*` agregadas en v9.14: Leandro pidió que no vivan dentro del
  plugin de hardware. Quedan en un plugin nuevo y dedicado, device-agnostic:
  `opendeck-tradingview` (no depende de `mirajazz` ni del K1 Pro, funciona con cualquier
  device de OpenDeck). Ver su propio changelog/manifest.
- `k1pro-plugin` vuelve a tener solo las 5 acciones RGB originales.

## [K1 Pro v9.14] - manifest 3.7.0

### ✨ Nuevas acciones — menú de herramientas de dibujo de TradingView

- 5 acciones Keypad nuevas (`tvtrendline`, `tvhorizontal`, `tvvertical`, `tvcross`, `tvfib`):
  al pulsar la tecla LCD asignada, mandan el atajo oficial de TradingView vía `ydotool key`
  (mismo mecanismo que `opendeck-key-macro`, requiere `ydotoold` corriendo). Atajos
  confirmados en la página oficial de TradingView (Alt+T, Alt+H, Alt+V, Alt+C, Alt+F —
  un atajo por primera letra, con Alt en Linux/Windows).
- Íconos oficiales reales: extraídos en vivo del DOM de la app de escritorio de TradingView
  vía Chrome DevTools Protocol (`--remote-debugging-port`), no capturas ni dibujados a mano
  — el SVG exacto que usa TradingView en su propia barra de herramientas, recoloreado a
  blanco y compuesto sobre el mismo fondo oscuro (`#1e1e23`) que el resto de los íconos del
  plugin. `dpkg -L tradingview` confirmó que la app no trae estos íconos en el paquete local
  (el chart se renderiza en vivo desde la web), así que la extracción por CDP fue la única
  vía para tener el ícono oficial real.
- Pendiente: quedan sin incorporar el resto de herramientas del flyout (Rayo, Línea de
  información, Línea extendida, Ángulo de tendencia, Canal paralelo, Tendencia de regresión,
  Plano superior/inferior, Canal desconectado, tridentes, extensión/canal/zona horaria/
  abanico/círculos/espiral/arcos/cuña de Fibonacci, herramientas de Gann) — ninguna tiene
  atajo Alt+letra por defecto documentado oficialmente; para sumarlas hace falta asignarles
  un atajo custom en TradingView (Configuración → Atajos de teclado) y decir cuál eligió
  cada una antes de generar la acción + ícono.

## [K1 Pro v9.13] - manifest 3.6.10

### 📌 Veredicto de hardware — BASECO es INERTE (fin de la investigación "dos capas")

- Barridos `k1pro_letras_test.py` + `k1pro_letras_test2.py` (2026-07-19): BASECO no pintó
  NADA en ningún efecto, modo, orden ni escala de hue (grados/16-bit). El "fondo azul" de
  fuegos artificiales (D1) era el fondo NATIVO del efecto — falso positivo. Este teclado
  (5548:1025) tiene UNA capa de color global; el comando BASECO existe en el configurador
  para otros modelos. "Letras de un color + efecto de otro" NO es posible.
- *(anim)* Se eliminan los controles muertos: checkbox/pickers de "Fondo" y "Letras"
  (PI → pi/anim-v5.html). `run_two_layer` → `run_two_color` (efecto + 2 colores alternando,
  sin BASECO). "Bandera banda diagonal" queda: banda celeste/blanco alternando.
- Lo que SÍ funciona (validado): color propio en cualquier efecto (con el orden LMOD→color
  de v9.12), estático de un color ("solo letras encendidas"), rainbow multicolor, custom
  A/B alternando, ciclado por pulsación/giro.

## [K1 Pro v9.12] - manifest 3.6.9

### 🐛 Bug Fixes — semántica REAL del firmware (validada en hardware, test limpio sin zombies)

- *(anim)* **Orden de comandos corregido en todas las rutas** (apply_firmware y two_layer):
  el firmware solo aplica COLOR/BASECO con el efecto YA corriendo — mandarlos antes del
  LMOD o en ráfaga se pierden (pregunta C1=NO del test). Ahora: LMOD primero → pausa
  250 ms → COLOR → pausa 120 ms → BASECO. Esta era la razón por la que los colores del
  PI "no aplicaban" ni siquiera en efectos de firmware.
- Semántica confirmada: A2/B2=SÍ (COLOR en vivo tiñe el efecto), B1=SÍ (el color persiste
  al cambiar de efecto), D1=SÍ + A3/B3=NO (**BASECO solo se renderiza en modo multicolor
  sw=0**; con color propio sw=1 el fondo no se dibuja — límite del firmware).
- *(pi)* Notas actualizadas (pi/anim-v4.html, cache-bust): el fondo requiere Multicolor.

## [K1 Pro v9.11] - manifest 3.6.8

### 🐛 Bug Fixes — procesos ZOMBIE (crítico)

- *(shutdown)* **El plugin quedaba zombie al cerrarse OpenDeck** si había una animación
  software corriendo: `shutdown()` cancelaba watcher/device pero NO el `ANIM_TOKEN`, así
  que el loop de animación seguía vivo y `tracker.wait()` no terminaba nunca. Encontrados
  4 zombies simultáneos (3.6.4/3.6.6/3.6.7×2, +20 h corriendo) pintando el anillo a la
  vez — la causa real de "los colores no aplican", "celeste/blanco sobre todo" y efectos
  no fluidos: cada prueba de color de las últimas sesiones estaba saboteada por zombies.
  Fix: `shutdown()` corta también la animación, y `tracker.wait()` tiene timeout de 5 s
  con salida forzada (red de seguridad si un write bloqueante quedara colgado).
- *(scripts)* `k1pro_fx.py::stop_opendeck` ahora también mata con SIGKILL cualquier
  `opendeck-k1pro-linux` sobreviviente antes de tocar el teclado.

## [K1 Pro v9.10] - manifest 3.6.7

### 🐛 Bug Fixes

- *(anim)* **Loop de animación huérfano** (causa del "fuegos artificiales se vuelve
  celeste/blanco a los 1.5 s"): cancelar el token viejo y registrar el nuevo se hacía en dos
  pasos sin lock común; con dos pulsaciones casi juntas (ciclando rápido) la segunda pisaba
  el token de la primera SIN cancelarla y ese loop quedaba repintando el COLOR para siempre.
  Ahora cancel+registro van bajo el mismo lock, y los loops chequean cancelación antes de
  su setup inicial (no pisan al efecto siguiente si nacieron muertos).
- *(anim)* Logs de ciclo de vida de cada loop software: `run_soft N START/FIN` y
  `two_layer START/FIN` — para ver en el log en tiempo real si quedó alguno vivo de más.

## [K1 Pro v9.9] - manifest 3.6.6

### 🚀 Features — dos capas de color de verdad

- *(anim)* **"Bandera banda diagonal (letras amarillas)"** (sw:13): banda celeste/blanca
  barriendo en diagonal (LMOD 8) sobre TODAS las teclas encendidas en amarillo fijo (BASECO).
  El color de la banda alterna celeste ↔ blanco cada 1.5 s por software.
- *(anim)* **"🎨 Custom: efecto + 2 colores + letras"**: elegís cualquiera de los 15 efectos
  de firmware, dos colores para el efecto (alternan cada 1.5 s) y un color fijo para las
  letras/teclas en reposo (BASECO). Motor nuevo `run_two_layer` en anim.rs.
- *(pi)* Panel renombrado a `pi/anim-v3.html` (cache-bust) y reorganizado: los controles de
  color de firmware solo se muestran para efectos fw/ciclar; los del custom solo en custom.
- Diagnóstico de la sesión: el log confirmó que el PI guarda bien; el "no salen los colores"
  era porque la animación seleccionada seguía siendo "Bandera Argentina" (software, pisa
  cualquier color del PI). Los colores solo aplican a efectos de firmware.

## [K1 Pro v9.8] - manifest 3.6.5

### 🐛 Bug Fixes / Diagnóstico

- *(pi)* **Cache-bust del property inspector de Animación RGB**: renombrado
  `pi/anim.html` → `pi/anim-v2.html`. El WebKit de OpenDeck cachea las páginas del PI, así
  que tras actualizar el plugin podía seguir mostrando el panel viejo (sin "⟳ Ciclar todas"
  ni pickers de color). El nombre nuevo fuerza la recarga.
- *(anim)* Log de diagnóstico en cada pulsación de la acción Animación RGB: settings crudos
  recibidos + qué se aplicó (lmod/fx/bg o sw). Para confirmar en el log si el ciclo y los
  colores están llegando desde el PI.

## [K1 Pro v9.7] - manifest 3.6.4

### 🚀 Features — Animación RGB

- *(anim)* **Modo "⟳ Ciclar todas"** en la acción "K1 Pro: Animación RGB": cada pulsación de
  la tecla (o push del knob) pasa a la siguiente animación de la lista (15 firmware + 12
  software, en el orden del selector). Girar el knob asignado también avanza/retrocede.
  El efecto fijo elegido en el PI sigue funcionando igual que antes.
- *(anim)* **Dos capas de color para efectos de firmware** (confirmado en el protocolo del
  configurador oficial: COLOR + BASECO son independientes):
  - **Color del efecto**: selector "Multicolor (rainbow)" (como hasta ahora, sw=0) o
    "Color propio" con picker (COLOR sw=1) — el color de las zonas animadas/letras.
  - **Color de fondo**: checkbox + picker aparte (BASECO, hue+saturación). Se ve en los
    efectos que dibujan sobre un fondo (fuegos artificiales, pixel, al toque, tormenta…).
  - Combinables: p.ej. fuegos artificiales con explosiones amarillas sobre fondo azul.
  - Nota: BASECO no lleva componente de brillo (es hue+sat); el brillo global sigue siendo
    LLUM. Las animaciones software no usan estos colores (traen el suyo).

## [K1 Pro v9.6] - manifest 3.6.3

### 🐛 Bug Fixes — inestabilidad "atajos muertos"

- *(inputs)* **Filtro anti-triplicado de push de knob**: el firmware manda cada pulsación de
  knob por TRIPLICADO (confirmado en hardware 2026-07-18: un press físico = 3 reports
  idénticos 0x25/0x30/0x31; las teclas LCD no duplican). Resultado: UN solo press de knob1
  disparaba el gesto "triple tap" y pasaba el device a STANDALONE sin querer → ningún atajo
  respondía hasta reconectar el teclado. Ahora los reports a <150 ms se colapsan en uno
  (tampoco llegan duplicados a las acciones de OpenDeck: antes un press = 2 dial_down).
- *(gesto)* **knob1 x3 ahora es toggle en ambos sentidos**: si el firmware queda en limbo tras
  el DIS (pantallas en negro, knobs mandando códigos de software en vez de DEVCFG, así que el
  giro brusco jamás dispara), knob1 x3 real vuelve a software sin reenchufar el teclado.
- *(gesto)* **Silencio de twists 1.5 s tras volver a software**: la cola del giro brusco
  llegaba a OpenDeck como dial_rotate normales (visto: ráfaga de 18) y menu-navigator
  cambiaba de profile solo, con doble recarga de imágenes/GIFs.

## [K1 Pro v9.3] - manifest 3.6.2

### 🎨 Tweaks

- *(rgb)* Más frecuencia en las animaciones software rápidas: **estroboscópico** (30→12 ms),
  **sirena policial** (70→35 ms) y **tormenta** (relámpagos más seguidos y fondo más ágil).

## [K1 Pro v9.2] - manifest 3.6.1

### 🐛 Bug Fixes

- *(rgb)* **Mapeo de efectos CORREGIDO**: la tabla nombre→LMOD estaba equivocada (venía del
  i18n; los índices 8-15 no coincidían con lo que hace el firmware). Ahora usa la tabla real
  del configurador oficial (`lightEffect.vue`), verificada en hardware (LMOD 8 = banda diagonal,
  no "al toque"). Corregido en `pi/anim.html`, `pi/effect.html` y el docstring de set_ring_effect.
  Tabla real: 0=estático 1=gradiente 2=respiración 3=onda 4=onda↑↓ 5=molino 6=fuente 7=fuegos
  8=banda 9=pixel 10=al toque 11=halo 12=torrente 13=grilla 14=ripple 15=juego.

## [K1 Pro v9.1] - manifest 3.6.0

### 🚀 Features — Animaciones RGB

- *(rgb)* Nueva acción **"K1 Pro: Animación RGB"**: elegís un efecto de una lista y se aplica
  al pulsar la tecla (o el knob). Incluye:
  - **13 efectos del firmware en modo MULTICOLOR (rainbow)**: gradiente, onda, molino, fuente,
    fuegos, al toque, pixel/matrix, torrente, ripple, halo, banda, grilla, onda vertical. Se
    activan con `set_ring_color_sw(0x00, …)` + LMOD (switchValue=0 = paleta rainbow del firmware).
  - **12 animaciones por software** que corren en el plugin: arcoíris suave, bandera argentina,
    latido, fuego, sirena policial, océano, estroboscópico, tormenta, disco, amanecer, neón,
    miami. Cada una es un loop async cancelable (una a la vez; activar otra o cualquier acción
    RGB manual la detiene). Portadas de `k1pro_fx.py`.
- *(rgb)* `set_ring_color_sw(sw, r, g, b)` en vendor-mirajazz expone el switchValue del comando
  COLOR (0=multicolor rainbow, 1=color propio). `set_ring_color` sigue usando sw=1.

## [K1 Pro v9.0] - manifest 3.5.0

### 🐛 Bug Fixes — Estabilidad (OpenDeck se cerraba solo)

- *(imágenes)* **Coalescing de frames**: `set_image` ahora solo guarda el JPEG crudo por
  botón; el decode+resize+reencode caro se hace UNA vez en `flush_pending`, no en cada frame.
  Con GIFs animados (que mandan decenas de frames/seg por botón) esto evita procesar cientos
  de imágenes por segundo — antes saturaba CPU/device y el plugin moría, llevándose OpenDeck.
- *(robustez)* Los `.await.unwrap()` sobre el canal a OpenDeck (`register_device`,
  `deregister_device`, `key_down/up`, `encoder_*`) ya **no panican**: se loguean y se sigue.
  Un hipo del socket con OpenDeck no vuelve a tumbar el plugin.
- *(robustez)* El parseo del data-url de imagen ya no hace `unwrap()`: un frame malformado
  se descarta con warning en vez de panic.
- *(logs)* "Reading updates" y "New update" bajados a `trace` (se imprimían ~28 veces/seg y
  llenaban el log con decenas de miles de líneas).

## [K1 Pro v8.12] - manifest 3.2.9

### 🚀 Features

- *(rgb)* **Acciones de OpenDeck para el anillo RGB**: "K1 Pro: Color RGB", "Efecto RGB",
  "Brillo RGB", "Velocidad RGB" — arrastrás la acción a una tecla, configurás color/efecto/
  brillo/velocidad en el property inspector, y al pulsar la tecla se aplica al anillo. Backend
  en ActionEventHandler::key_down → set_ring_color/effect/brightness/speed. PIs en pi/*.html.
- *(knobs)* El **press de knob1 ahora se reenvía a OpenDeck** (usable como control). El
  triple-tap rápido sigue disponible para ir a los menús nativos (standalone). Los 3 knobs
  (giro + press) quedan disponibles para asignar en OpenDeck (volumen, etc.).

## [K1 Pro v8.11] - manifest 3.2.8

### 🐛 Bug Fixes

- *(images)* **Calidad default 90 → 70.** Confirmado en hardware: el contenido con texto/líneas
  finas (reloj, monitor de temperatura, ciertos iconos) se DESFASA a q90 pero sale bien a q70
  (la calidad más baja suaviza la alta frecuencia que el firmware no traga). Los logos suaves
  siguen viéndose bien. Subila con K1PRO_JPEG_QUALITY=90 si querés logos más nítidos.

## [K1 Pro v8.10] - manifest 3.2.7

### 🐛 Bug Fixes

- *(images)* **Resize default NEAREST → Lanczos3.** OpenDeck manda iconos 144×144; bajarlos a
  64×64 con NEAREST (ratio 2.25× no-entero) generaba aliasing/alta frecuencia que el firmware
  glitcheaba/desfasaba. Lanczos (suave) lo evita en cualquier ratio. NEAREST andaba con
  yahoo2.png solo porque es ratio entero (8×). Override: K1PRO_RESIZE=nearest|triangle|...

## [K1 Pro v8.9] - manifest 3.2.6

### 🐛 Bug Fixes / Diagnostics

- *(images)* `K1PRO_IMAGE_GAP_MS` default 5 → **1000 ms**. La prueba que funcionaba mandaba la
  MISMA imagen (gap chico OK); el plugin manda imágenes DISTINTAS por tecla, y el firmware se
  desincroniza con distintas en ráfaga (auditoría). El test multi con distintas usaba ~1 s.
- *(diag)* Dump de la ENTRADA de OpenDeck (`in_posN_*.jpg`) + log de dimensiones, además del
  output. Es el dato que faltaba para comparar contra py_yahoo.

## [K1 Pro v8.8] - manifest 3.2.5

### 🐛 Bug Fixes

- *(images)* **Default de subsampling vuelve a 4:4:4.** Prueba controlada en hardware (mismo
  yahoo, q90, 3 chunks): 4:4:4 PERFECTO, 4:2:0 cortado+glitch. El firmware necesita 4:4:4 con
  mozjpeg; revierte el cambio equivocado de v8.7. Se mantiene el tope de tamaño con calidad
  adaptativa (≤~3 chunks). Receta final: 4:4:4 + JPEG ≤ K1PRO_JPEG_MAX_BYTES (2900).

## [K1 Pro v8.7] - manifest 3.2.4

### 🐛 Bug Fixes

- *(images)* **Tope de tamaño con calidad adaptativa.** Confirmado en hardware (3 análisis
  convergentes): el firmware corta los JPEG de >3 chunks (>~3072 B), sin importar
  subsampling/calidad/timing. El encoder ahora baja la calidad hasta que el JPEG entra en
  `K1PRO_JPEG_MAX_BYTES` (default 2900 ≈ <3 chunks). Default de subsampling pasa a 4:2:0
  (más chico). Esto era lo único que faltaba: el resto del pipeline ya estaba bien.

## [K1 Pro v8.6] - manifest 3.2.3

### 🐛 Bug Fixes

- *(images)* **Escritura SOLO por fd bloqueante en Linux; eliminado el fallback a async-hid.**
  `async-hid::write_output_report` ignora los writes PARCIALES en release (`debug_assert_eq!` es
  no-op), y un report truncado producía "glitch + desfase vertical". Ahora, si no se puede abrir
  el hidraw bloqueante, el device falla fuerte (no escribe mal). Es el sospechoso #1 del desfase.

### 🔍 Diagnostics

- *(images)* `K1PRO_DUMP_DIR=/ruta`: vuelca el JPEG EXACTO que el plugin manda a cada tecla
  (`k1pro_keyN.jpg`). Permite reenviarlo con `k1pro-test rawgrid` y separar encode vs envío.

## [K1 Pro v8.5] - manifest 3.2.2

### 🐛 Bug Fixes

- *(images)* **Causa raíz del corte aislada: era el ALPHA, no el gap ni el encoder.** Componer
  RGBA sobre negro (vs descartar el alpha como PIL) cambiaba píxeles de borde y el firmware
  cortaba. El plugin ya descarta el alpha (`into_rgb8()`), así que no tenía ese bug; el corte
  reportado venía de la entrega/timing viejos. Confirmado en hardware con el banco de pruebas.
- *(images)* `K1PRO_IMAGE_GAP_MS` default 1000 → **5 ms**. El gap entre teclas resultó
  irrelevante (gap de 1 ms ya dibuja las 6 perfectas); el perfil ahora se pinta casi instantáneo
  en vez de ~6 s. Sigue tunable por entorno.

## [K1 Pro v8.4] - manifest 3.2.1

### 🐛 Bug Fixes

- *(images)* **Causa real del corte multi-tecla**: el firmware necesita ~1 s para ASENTAR
  cada imagen antes de la siguiente (como `k1pro_6test.py`, el único confirmado perfecto en 6
  teclas). Defaults: `K1PRO_IMAGE_GAP_MS=1000` (antes 2) entre imágenes y `K1PRO_CHUNK_DELAY_MS=18`
  (antes 2) entre chunks. Ambos tunables por entorno para buscar el mínimo que no corta.
- *(images)* `flush` ahora vacía el cache con lock corto y envía con los gaps fuera del lock,
  para no bloquear los `set_image` entrantes durante los ~6 s del dibujado.

## [K1 Pro v8.3] - manifest 3.2.0

### 🐛 Bug Fixes

- *(images)* Respiro tras CADA chunk incluido el último (antes del STP), configurable con
  `K1PRO_CHUNK_DELAY_MS` (default 2). Evita el STP pegado al último chunk que cortaba TODAS
  las imágenes en multi-tecla.
- *(images)* Respiro entre imágenes en el flush (`K1PRO_IMAGE_GAP_MS`, default 2) como margen.
- *(device)* Selección de hidraw por **Report ID 0x04** en el report_descriptor (criterio del
  configurador oficial), más robusto que la heurística input1/última.

### 🚀 Features

- *(rgb)* Control del anillo RGB: `set_ring_color/effect/speed/brightness/base` en el Device,
  y configuración al arrancar por entorno: `K1PRO_RGB_COLOR=rrggbb`, `K1PRO_RGB_EFFECT=0..15`,
  `K1PRO_RGB_SPEED=N`, `K1PRO_RGB_BRIGHT=0..100`, `K1PRO_RGB_BASE=rrggbb`. Listo para
  enganchar a acciones de OpenDeck más adelante.

## [0.9.5] - 2026-02-27

### 🚀 Features

- *(device)* Add support for Womier D15 (#32) (#33)
- *(device)* Add support for Ajazz AKP153R (rev. 2) (#35)

## [0.9.4] - 2025-11-23

### 🚀 Features

- *(device)* Add support for Soomfon Stream Controller XF-CN001 (1500:3003) (#27)
- Move some debug logs to info

### 📚 Documentation

- *(readme)* Removed correction about Soomfon Stream Controller

## [0.9.3] - 2025-09-24

### 🐛 Bug Fixes

- *(device)* Fixed incorrect device mappings for akp153, again...

## [0.9.2] - 2025-09-19

### 🐛 Bug Fixes

- *(udev)* Removed unneeded udev rules, removed plugdev

### 💼 Other

- *(ci)* Added git cliff config
- *(just)* Added release command

### ⚙️ Miscellaneous Tasks

- Reduce log level to info

## [0.9.1] - 2025-09-17

### 🐛 Bug Fixes

- *(device)* Fixed incorrect mappings for akp153

## [0.9.0] - 2025-09-11

### 💼 Other

- *(deps)* Bump mirajazz to v0.9.0

### 🚜 Refactor

- Replace supports_both_states with pv 3

## [0.8.0] - 2025-09-10

### 💼 Other

- *(deps)* Bump mirajazz to v0.8.1

### 🚜 Refactor

- Migrate to protocol_version instead of is_v2 bool

### ⚙️ Miscellaneous Tasks

- Added soomfon studio control deck to readme

## [0.7.4] - 2025-08-30

### 🚀 Features

- *(device)* Add support for Mars Gaming MSD-ONE (#15)

## [0.7.3] - 2025-08-20

### ⚙️ Miscellaneous Tasks

- Replace HSV293 with HSV293S in icon and README
- Replace HSV293 with HSV293S in manifest

## [0.7.2] - 2025-08-16

### 🚀 Features

- *(device)* Added mappings for HSV293SV3_1005 (#11)

## [0.7.1] - 2025-08-10

### 🚀 Features

- *(device)* Added mappings for HSV293SV3 (#9)

## [0.7.0] - 2025-08-03

### 🚀 Features

- *(device)* Add support for Ajazz AKP153E (rev. 2) (#8)

### 💼 Other

- *(deps)* Bump mirajazz to v0.7.0

## [0.6.2] - 2025-07-16

### 🚀 Features

- *(device)* Add support for TMICE Stream Controller (#6)

## [0.6.1] - 2025-07-15

### ⚙️ Miscellaneous Tasks

- *(readme)* Added maddog gk150k to supported devices in readme

## [0.6.0] - 2025-06-29

### 🚀 Features

- V1 and v2 device support in kinds

### 🐛 Bug Fixes

- [**breaking**] Hardcode serial number for v1 devices, suffix id with the device type

### 📚 Documentation

- Document known issue about serial number

## [0.5.0] - 2025-06-28

### 🚀 Features

- Backport crosscompilation stuff from akp03

### 🐛 Bug Fixes

- Added missing udev rules for Maddog GK150K, fixes #4

### 💼 Other

- *(deps)* Bumped mirajazz to 0.6.2 to fix macOS issue
- Remove custom dockerfile since cargo-zigbuild updated docker image to rust 1.87.0

## [0.4.0] - 2025-06-17

### 🚀 Features

- Added Mad Dog GK150K mappings

### 🚜 Refactor

- [**breaking**] Akp03 changes backport step 1/4
- [**breaking**] Akp03 changes backport step 2/4
- [**breaking**] Akp03 changes backport step 3/4
- [**breaking**] Akp03 changes backport step 4/4

### ⚙️ Miscellaneous Tasks

- Update version information in readme

## [0.3.0] - 2025-05-14

### 🚀 Features

- Handle sigterm to properly shutdown device when OS shuts down

### ⚙️ Miscellaneous Tasks

- Rename release build file

## [0.2.0] - 2025-05-05

### 🚀 Features

- Device shutdown on close

### 🚜 Refactor

- Move device namespace to const in mappings

### ⚙️ Miscellaneous Tasks

- More detailed comment about DEVICE_NAMESPACE

## [0.1.0] - 2025-04-29

### 🚀 Features

- First version, mostly copy of akp03 plugin with input handling for akp153

<!-- generated by git-cliff -->
