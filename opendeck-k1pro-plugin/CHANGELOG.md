# Changelog

All notable changes to this project will be documented in this file.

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
