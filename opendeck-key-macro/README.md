# opendeck-key-macro

Plugin de [OpenDeck](https://github.com/nekename/OpenDeck) para asignar una tecla o
combinación de teclado a un botón **escribiéndola directamente como texto**, con el ícono
generado automáticamente mostrando esa combinación.

**Genérico**: no depende del protocolo del K1 Pro ni de ningún hardware específico.

## Por qué existe (en vez de usar "Simulated Input" de OpenDeck)

La acción nativa de OpenDeck para simular teclado usa la crate `enigo`, que en Linux por
defecto inyecta eventos vía X11/XTest. En una sesión **Wayland** nativa esos eventos solo
llegan a ventanas XWayland, no a ventanas Wayland nativas, y varios compositores los
bloquean por seguridad — el resultado es que la tecla simplemente no hace nada.

Este plugin usa **[`ydotool`](https://github.com/ReimuNotMoe/ydotool)**, que inyecta a
nivel kernel (`/dev/uinput`), funcionando igual en X11 y en Wayland sin importar el
compositor.

## Sintaxis

Separá las teclas con `+`:

- **Modificadores**: `ctrl`, `alt`, `shift`, `win`/`meta`/`cmd`.
- **Alias de teclas especiales**: `del`, `ins`, `pgup`, `pgdn`/`pgdw`, `home`, `end`,
  `esc`, `enter`, `space`, `tab`, `backspace`.
- **Letras, números, símbolos sueltos** (`@`, `v`, `5`) y **F1**–**F24**: se escriben tal
  cual, sin alias.

Ejemplos: `ctrl+del`, `ctrl+alt+t`, `ctrl+v`, `pgdn`.

Internamente, el plugin traduce esos alias cortos al nombre exacto de tecla que `ydotool`
necesita recibir (ej. `pgdw` → `PageDown`) — escribir el alias corto sin esta traducción no
da error, pero tampoco hace nada, porque `ydotool` no valida nombres de tecla.

## Ícono personalizable

- **Fondo**: imagen propia (subida desde el inspector de propiedades, recortada tipo
  "cover" al cuadrado de la tecla) o negro liso por defecto.
- **Tamaño de letra**: 12 a 96px.
- **Negrita** y **cursiva**, combinables.
- El texto se dibuja con un contorno negro automático para que se lea sobre cualquier
  fondo, con salto de línea automático si el combo no entra en una sola línea.

## Requisitos

- `ydotool` instalado.
- `ydotoold` (el daemon) corriendo. En Wayland es obligatorio; en X11 puede funcionar sin
  él pero con más latencia.

### Setup de `ydotool`/`ydotoold` en Linux

```bash
sudo apt install -y ydotool ydotoold   # Debian/Ubuntu; en otras distros, paquete equivalente

# Daemon como servicio de usuario systemd (no requiere sudo en cada arranque):
mkdir -p ~/.config/systemd/user
cat > ~/.config/systemd/user/ydotoold.service <<'EOF'
[Unit]
Description=ydotool daemon

[Service]
ExecStart=/usr/bin/ydotoold
Restart=on-failure

[Install]
WantedBy=default.target
EOF

systemctl --user daemon-reload
systemctl --user enable --now ydotoold
```

El usuario debe pertenecer al grupo `input` para que `/dev/uinput` sea accesible sin sudo
(usualmente ya lo está; si no: `sudo usermod -aG input $USER` y reiniciar sesión).

## Compilar

```bash
just package
```

Genera `build/com.community.opendeck-key-macro.sdPlugin/` y el `.zip` instalable. Incluye
las fuentes DejaVu Sans embebidas en el binario (ver `CREDITS.md` en la raíz del repo).

## Instalar

En OpenDeck: **Plugins → Install from file**, elegí el `.zip`.
