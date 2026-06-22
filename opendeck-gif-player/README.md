# opendeck-gif-player

Plugin de [OpenDeck](https://github.com/nekename/OpenDeck) que anima un `.gif` en loop, a
su velocidad nativa, en cualquier tecla con pantalla LCD.

**Genérico**: no depende del protocolo del K1 Pro ni de ningún hardware específico — solo
llama a `setImage` como cualquier otro plugin (reloj, gráfico de hardware, etc.). El driver
del dispositivo (`opendeck-k1pro-plugin` u otro) es el que recibe esas imágenes y las manda
a la pantalla física.

## Por qué existe

OpenDeck no anima un `.gif` asignado como ícono estático: manda un único frame y nunca más.
Este plugin decodifica el GIF completo y hace su propio loop, mandando cada frame con
`setImage` y respetando el delay nativo de cada cuadro.

## Qué hace

- Elegís un archivo `.gif` desde el inspector de propiedades de la tecla; se reproduce en
  loop indefinidamente.
- Acción opcional al pulsar la tecla (no afecta la animación, sigue en su propio loop):
  - Abrir una URL.
  - Ejecutar un comando o lanzar una app.
  - Simular una combinación de teclas vía `ydotool` (sintaxis libre, ej. `ctrl+alt+t`,
    `alt+F4` — sin alias de teclas especiales; para eso usar `opendeck-key-macro`).

## Requisitos

- Para la acción "hotkey": `ydotool` instalado y accesible en el `PATH` (no necesita
  `ydotoold` corriendo si vas a usar `ydotool` con xdotool/X11 — en Wayland sí necesitás el
  daemon, ver el README de `opendeck-key-macro` para el setup completo).

## Compilar

```bash
just package
```

Genera `build/com.community.opendeck-gif-player.sdPlugin/` y el `.zip` instalable.

## Instalar

En OpenDeck: **Plugins → Install from file**, elegí el `.zip`.
