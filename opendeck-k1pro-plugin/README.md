# OpenDeck — Stream Dock K1 Pro (plugin no oficial)

Plugin de OpenDeck para el **HOTSPOTEK / Mirabox Stream Dock K1 Pro** (`5548:1025`, firmware V3),
que usa el protocolo "CRT". Fork del plugin `opendeck-akp153` de 4ndv, adaptado a:

- Layout **2×3 = 6 teclas LCD + 3 knobs** (el akp153 es 3×6 sin knobs).
- PID `5548:1025` como `Kind::K1Pro`, protocolo v3.
- Imagen **JPEG 64×64** (el akp153 usa 85/95).
- Envío de `CONNECT` al iniciar + keepalive cada 2s (sin esto el firmware vuelve a standalone).
- Mapeo de los 3 knobs a encoders (giro = EncoderTwist, pulsar = EncoderDown/Up).

## Requisitos de compilación

- Rust 1.87+ con target `x86_64-unknown-linux-gnu`:
  ```
  rustup target add x86_64-unknown-linux-gnu
  ```
- `just` (https://just.systems) y `zip`.

## Compilar

```
just package
```

Genera `build/com.community.opendeck-k1pro.sdPlugin/` y el zip
`build/opendeck-k1pro.plugin.zip`.

Si preferís sin `just`:
```
cargo build --release --target x86_64-unknown-linux-gnu --target-dir target/plugin-linux
mkdir -p build/com.community.opendeck-k1pro.sdPlugin
cp -r assets manifest.json build/com.community.opendeck-k1pro.sdPlugin/
cp target/plugin-linux/x86_64-unknown-linux-gnu/release/opendeck-k1pro \
   build/com.community.opendeck-k1pro.sdPlugin/opendeck-k1pro-linux
```

## Instalar

1. En OpenDeck: **Plugins → Install from file** y elegí el `.zip` (o copiá la carpeta
   `.sdPlugin` al directorio de plugins de OpenDeck).
2. Copiá las reglas udev y recargá:
   ```
   sudo cp 40-opendeck-k1pro.rules /etc/udev/rules.d/
   sudo udevadm control --reload-rules && sudo udevadm trigger
   ```
3. Desenchufá y reenchufá el teclado. Reiniciá OpenDeck.

## Estado / riesgos conocidos (leer antes de probar)

Este fork está armado a partir de ingeniería inversa del protocolo y NO se pudo compilar
ni probar en hardware antes de entregártelo. Puntos donde puede fallar y cómo diagnosticar:

1. **Detección.** Lo primero a confirmar: que OpenDeck liste "Stream Dock K1 Pro". Si dice
   "No devices detected", revisá las reglas udev y que el PID sea `1025` (`lsusb`).

2. **CONNECT/handshake.** mirajazz v3 manda `DIS`+`LIG` al iniciar y `CONNECT` en keep_alive().
   Agregamos `keep_alive()` al iniciar + cada 2s. Si las teclas aparecen pero NO disparan
   acciones (siguen mostrando el menú interno del firmware), puede faltar parte del handshake
   (en nuestro driver Python mandábamos además WEB/LAYER/RGBS). En ese caso hay que extender
   el `initialize()` — avisá y lo resolvemos.

3. **Knobs.** El mapeo de códigos (0x50/0x51/0x60/0x61/0x90/0x91 giro; 0x25/0x30/0x31 pulsar)
   está en `src/inputs.rs`. Si un knob hace lo de otro, o el giro va al revés, se ajusta ahí.

4. **Imagen 64×64 / rotación.** Si los íconos salen rotados o glitchados, cambiar `Rot270`
   y/o `ImageMirroring` en `src/mappings.rs` (`get_image_format_for_key`).

5. **Logs.** OpenDeck guarda logs de plugin; corré OpenDeck desde terminal para ver los
   `log::info!`/`log::error!` de este plugin (especialmente "Processing input: 0x..").

## Basado en

- `opendeck-akp153` y `mirajazz` de Andrey Viktorov (4ndv) — GPL-3.0.

## Toggle standalone ↔ software (gesto por knob)

A partir de la v0.4.0 el plugin alterna entre modo software (OpenDeck) y el modo
standalone nativo del teclado **sin scripts externos**, usando un gesto:

- **Triple-pulsación de knob1** (3 pulsaciones rápidas, < 0.9 s) estando en software
  → el teclado vuelve a sus menús nativos (teclas dedicadas Insert/Home/PgUp/PgDn/End/Delete).
  El plugin deja de mandar keepalive pero sigue escuchando.
- **Triple-toque de knob1/knob2** estando en standalone (el firmware emite DEVCFG)
  → el plugin rehace el handshake y OpenDeck retoma el control, reenviando las imágenes.

Notas:
- La **pulsación de knob1 queda reservada** para el toggle (no se reenvía a OpenDeck como
  acción de encoder). El **giro de knob1** y los knobs 2 y 3 siguen disponibles.
- Parámetros ajustables en `src/device.rs`: `TOGGLE_TAPS` (cantidad de toques) y
  `TOGGLE_WINDOW` (ventana de tiempo).
