# opendeck-k1pro-plugin

Driver de [OpenDeck](https://github.com/nekename/OpenDeck) para el **HOTSPOTEK / Mirabox
Stream Dock K1 Pro** (`5548:1025`, protocolo "CRT" v3). Sin esto, el dispositivo en Linux
solo funciona en modo standalone (menús internos del firmware).

Validado en hardware real: respuesta de teclas LCD, ciclo de color/efecto/brillo/velocidad
del anillo RGB (al pulsar o al girar los knobs), y los 3 knobs (giro + pulsación)
disponibles como encoders en el editor de OpenDeck.

## Qué hace

- Detecta el dispositivo y mantiene el handshake/keepalive (sin esto el firmware vuelve
  solo al modo standalone a los pocos segundos).
- Manda una imagen JPEG 64×64 a cada una de las **6 teclas LCD** (layout 2×3).
- Acciones para el **anillo RGB**: color, efecto (16 modos), brillo, velocidad —
  asignables a cualquier tecla.
- Reenvía los **3 knobs** (giro + pulsación) a OpenDeck como encoders.
- Gesto de **triple-tap del knob1**: alterna entre modo software (OpenDeck) y los menús
  nativos del firmware, sin desenchufar el dispositivo.

## Diferencias respecto al fork base (`opendeck-akp153`)

- Layout **2×3 = 6 teclas LCD + 3 knobs** (el akp153 original es 3×6 sin knobs).
- PID `5548:1025` registrado como `Kind::K1Pro`, protocolo v3.
- Imagen **JPEG 64×64** (el akp153 usa 85/95).
- `CONNECT` al iniciar + keepalive cada 2s (sin esto el firmware vuelve a standalone).
- Mapeo de los 3 knobs a encoders (giro = `EncoderTwist`, pulsar = `EncoderDown/Up`).

## Configuración de imagen — la receta que funciona

Por las dudas se necesite ajustar para otra unidad/firmware: la combinación validada que
evita el glitch de imágenes cortadas es:

- Resize con **Lanczos3** (NEAREST genera aliasing visible al bajar de 144×144 a 64×64).
- Imágenes estáticas: subsampling **4:4:4 calidad 70** por defecto, **descartar el canal
  alpha** (no componerlo sobre negro) — esto era la causa real del glitch histórico, no el
  encoder JPEG usado (da igual mozjpeg, PIL o la crate `image`, si los píxeles de entrada
  son iguales el resultado es igual).
- Tope de **3 chunks (~2900 bytes)** por imagen.
- `packet_size` **1023** bytes (no 1024), escritura **bloqueante** directa al `hidraw`
  (una implementación async con writes parciales pierde datos).
- **~1 segundo** de espacio entre teclas distintas al mandar varias imágenes en ráfaga.
- Rotación: `Rot90` del plugin = `ROTATE_270` de PIL.

Variables de entorno disponibles (ver `src/`): `K1PRO_JPEG_QUALITY` (default 70, subir a
90 para logos nítidos si no hay texto fino que se desfase).

## Requisitos de compilación

- Rust (edición 2024) con target `x86_64-unknown-linux-gnu`:
  ```
  rustup target add x86_64-unknown-linux-gnu
  ```
- [`just`](https://just.systems) y `zip`.

## Compilar

```bash
just package
```

Genera `build/com.community.opendeck-k1pro.sdPlugin/` y el `.zip` instalable.

Sin `just`:
```bash
cargo build --release --target x86_64-unknown-linux-gnu --target-dir target/plugin-linux
mkdir -p build/com.community.opendeck-k1pro.sdPlugin
cp -r assets manifest.json build/com.community.opendeck-k1pro.sdPlugin/
cp target/plugin-linux/x86_64-unknown-linux-gnu/release/opendeck-k1pro \
   build/com.community.opendeck-k1pro.sdPlugin/opendeck-k1pro-linux
```

## Instalar

1. En OpenDeck: **Plugins → Install from file**, elegí el `.zip`.
2. Copiá las reglas udev y recargá:
   ```bash
   sudo cp 40-opendeck-k1pro.rules /etc/udev/rules.d/
   sudo udevadm control --reload-rules && sudo udevadm trigger
   ```
3. Desenchufá y reenchufá el teclado. Reiniciá OpenDeck.

Si OpenDeck dice "No devices detected": confirmá el PID con `lsusb` (debe ser `5548:1025`)
y revisá que las reglas udev se hayan aplicado.

## Toggle standalone ↔ software (gesto por knob)

- **Triple-pulsación de knob1** (3 toques rápidos, < 0.9 s) estando en software → el
  teclado vuelve a sus menús nativos (teclas dedicadas Insert/Home/PgUp/PgDn/End/Delete).
  El plugin deja de mandar keepalive pero sigue escuchando.
- **Triple-toque de knob1/knob2** estando en standalone (el firmware emite `DEVCFG`) → el
  plugin rehace el handshake y OpenDeck retoma el control, reenviando las imágenes.
- La **pulsación de knob1 queda reservada** para el toggle (no se reenvía como acción de
  encoder). El **giro de knob1** y los knobs 2 y 3 siguen disponibles para asignar.
- Parámetros ajustables en `src/device.rs`: `TOGGLE_TAPS` y `TOGGLE_WINDOW`.

## Basado en / créditos

Ver [`CREDITS.md`](../CREDITS.md) en la raíz del repo.
