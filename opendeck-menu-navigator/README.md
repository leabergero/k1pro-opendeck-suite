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
- **Knob 3**: sube/baja el volumen general (presión = mute/unmute), vía `wpctl`
  (PipeWire).
- Desde la v1.1.0: puede crear Profiles nuevos directamente desde el propio plugin
  (escribe el JSON de Profile de OpenDeck).
- Desde la v1.1.9: knob1/knob2/knob3 se sincronizan siempre con lo configurado en el
  Profile "Default" — basta con asignarlos una vez ahí y se propagan solos a cualquier
  Profile nuevo, sin tener que reasignarlos a mano en cada menú.
- Desde la v1.1.10: knob1/knob2 tienen debounce. El encoder físico dispara un evento de
  giro por cada detent que pasa, así que un solo gesto (por ejemplo media vuelta) generaba
  varios eventos seguidos y el menú saltaba 5, 6 o más posiciones de una sola pasada. Ahora
  los ticks de un mismo gesto se acumulan y la navegación se ejecuta recién cuando pasan
  250ms sin ningún tick nuevo de ese knob — siempre 1 solo paso de menú por gesto. Esto
  agrega ~250ms de demora entre que se termina de girar y que el menú reacciona; el valor
  está en `ROTATE_QUIET_PERIOD` (`src/main.rs`). Knob3 (volumen) no tiene este debounce:
  responde a cada tick de inmediato, como se espera de un control continuo.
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
