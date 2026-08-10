# Créditos y fuentes

## Protocolo del K1 Pro

El protocolo USB/HID propio del HOTSPOTEK / Mirabox Stream Dock K1 Pro **no está
documentado públicamente** por el fabricante (confirmado por su staff en su Discord
oficial: no hay planes de publicar especificaciones). El protocolo "CRT" usado en
`opendeck-k1pro-plugin` se obtuvo por **ingeniería inversa**, principalmente:

- Captura y desminificación del configurador oficial WebHID (la app web que usa el
  fabricante para configurar el dispositivo desde el navegador).
- Comparación contra el protocolo ya documentado de dispositivos hermanos de la misma
  familia (Mirabox/Ajazz "akp1xx"/"akp0xx") en el proyecto `mirajazz`.

## `opendeck-k1pro-plugin` (el driver)

- Es un **fork de `opendeck-akp153`**, de **Andrey Viktorov ([4ndv](https://github.com/4ndv))**
  — GPL-3.0. Adaptado al layout y PID específicos del K1 Pro (ver el `README.md` del
  plugin para el detalle de qué se cambió).
- Usa **[`mirajazz`](https://github.com/4ndv/mirajazz)** (vendoreada en
  `vendor-mirajazz/`), también de 4ndv — **MPL-2.0**, compatible con el GPL-3.0 del resto
  del proyecto. `mirajazz` es a su vez un hard-fork de
  [`elgato-streamdeck`](https://github.com/streamduck-org/elgato-streamdeck)
  (streamduck-org), con el código específico de Elgato removido y soporte para
  dispositivos Mirabox/Ajazz agregado.

## `opendeck-key-macro`

- Usa **[`ydotool`](https://github.com/ReimuNotMoe/ydotool)** (Reimu NotMoe — licencia MIT)
  para simular teclado a nivel kernel (`/dev/uinput`), necesario porque la alternativa
  estándar de OpenDeck (`enigo`, vía X11/XTest) no llega a ventanas Wayland nativas.
- Las fuentes embebidas en `assets/fonts/` (`Regular.ttf`, `Bold.ttf`, `Italic.ttf`,
  `BoldItalic.ttf`) son **DejaVu Sans**, derivadas de Bitstream Vera —
  Copyright (c) 2003 Bitstream, Inc., cambios de DejaVu en dominio público, bajo la
  licencia Bitstream Vera (libre redistribución; el único requisito es no llamar a una
  fuente modificada "Bitstream" o "Vera" — acá no se modificaron). Fuente:
  [dejavu-fonts.github.io](https://dejavu-fonts.github.io/).

## `opendeck-tradingview`

- Usa **[`ydotool`](https://github.com/ReimuNotMoe/ydotool)**, mismo mecanismo y misma
  licencia (MIT) que `opendeck-key-macro`.
- Los **atajos de teclado** (qué tecla hace qué) son los oficiales publicados por
  TradingView en [tradingview.com/support/shortcuts](https://es.tradingview.com/support/shortcuts/).
- Los **íconos** de las 54 acciones son ilustraciones de **TradingView, Inc.**, extraídas
  en vivo del DOM real de la app de escritorio (barra de herramientas del chart y página de
  atajos) vía Chrome DevTools Protocol — no están empaquetados en la app, TradingView no
  publica un asset pack de sus íconos. Se usan acá únicamente para identificar visualmente
  cada acción dentro de este plugin de interoperabilidad. **"TradingView" es marca
  registrada de TradingView, Inc.** Este proyecto no está afiliado, respaldado ni
  patrocinado por TradingView, Inc.
- Las 34 acciones sin ícono propio en TradingView usan la misma fuente DejaVu Sans
  (`Bold.ttf`) de `opendeck-key-macro`, ver arriba.

## Todos los plugins

- **[`openaction`](https://crates.io/crates/openaction)**: crate Rust que implementa el
  protocolo de comunicación (WebSocket) entre un plugin y OpenDeck/Stream Deck — usado
  como base de los 5 plugins (manejo de eventos `keyDown`, `willAppear`, `setImage`,
  `setTitle`, etc.).
- **[OpenDeck](https://github.com/nekename/OpenDeck)** (nekename): el software host para
  el que están escritos todos estos plugins.
- Resto de dependencias de Rust (`image`, `imageproc`, `ab_glyph`, `tokio`, `serde`,
  `base64`, `simplelog`, etc.): cada una bajo su propia licencia MIT/Apache-2.0 dual,
  estándar en el ecosistema Rust — ver `Cargo.lock` de cada plugin para el árbol completo
  de versiones exactas.
