# opendeck-menu-navigator

Plugin de [OpenDeck](https://github.com/nekename/OpenDeck) para navegar los **Profiles**
nativos de OpenDeck girando los knobs/encoders, en vez de tener que tocar la pantalla o
abrir el editor.

**Genérico**: funciona con cualquier dispositivo OpenDeck que tenga al menos un encoder
asignable (knob/dial). No depende del protocolo del K1 Pro.

## Qué hace

- No inventa un sistema de menús propio: usa los **Profiles** que ya existen en OpenDeck.
- Convención de nombres: un Profile llamado `"Trabajo - Edición"` pertenece al grupo
  `"Trabajo"`, submenú `"Edición"` (separador `" - "`).
- **Knob 1**: cicla entre grupos (el prefijo antes de `" - "`).
- **Knob 2**: cicla entre los submenús dentro del grupo actual.
- Desde la v1.1.0: puede crear Profiles nuevos directamente desde el propio plugin
  (escribe el JSON de Profile de OpenDeck).
- Internamente usa el evento `switchProfile` de OpenDeck, que no está documentado
  públicamente — encontrado por ingeniería inversa de los binarios de OpenDeck.

## Compilar

```bash
just package
```

Genera `build/com.community.opendeck-menu-navigator.sdPlugin/` y el `.zip` instalable.

## Instalar

En OpenDeck: **Plugins → Install from file**, elegí el `.zip`.

## Estado conocido

Si el giro de un knob no dispara el cambio de menú, confirmar que el driver del
dispositivo (ej. `opendeck-k1pro-plugin`) tenga el bloque `"Encoder"` +
`TriggerDescription` en su `manifest.json` — sin eso, OpenDeck no expone el evento de giro
del encoder a ningún plugin, sea cual sea.
