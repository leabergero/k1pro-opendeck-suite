# opendeck-tradingview

Plugin de [OpenDeck](https://github.com/nekename/OpenDeck) que asigna **54 atajos oficiales
de teclado de [TradingView](https://www.tradingview.com/)** a botones, cada uno con su
ícono: herramientas de dibujo (Trend Line, Fibonacci, Rectángulo...), controles del gráfico
(zoom, deshacer, capturas), Trading (comprar/vender, DOM), Alertas y Watchlist/Analizador.

**Genérico**: no depende del protocolo del K1 Pro ni de ningún hardware específico. Funciona
con cualquier dispositivo soportado por OpenDeck.

## Por qué solo estos 54 y no "todos los atajos"

TradingView **no permite asignar atajos de teclado personalizados** — solo se pueden
automatizar los que ya vienen fijos de fábrica. Este plugin cubre los de las secciones
Gráfico, Indicadores y dibujos, Trading, Alertas y Watchlist/Analizador de la
[página oficial de atajos](https://es.tradingview.com/support/shortcuts/), excluyendo:

- **Alternativas por mouse** (clic, doble clic, arrastre, rueda) — no automatizables por
  teclado.
- **Un solo modificador suelto** (ej. "Mayús" solo) — son gestos de mouse+modificador, no
  atajos de teclado reales.
- **Acciones sin combo fijo** (ej. "Cambiar símbolo" = cualquier tecla con letra) — no hay
  una tecla única que asignar.
- Quedan afuera **Editor Pine Script®** (atajos de edición de código, ~50) y
  **Aplicación Desktop** (pestañas/zoom de la app Electron, genérico no específico de
  trading) — no se armaron acciones para esas dos secciones.
- Algunas acciones de secciones distintas comparten el mismo combo físico según qué panel
  esté enfocado en TradingView (ej. "Añadir alerta" aparece en Gráfico y en Alertas con el
  mismo `Alt+A`) — están dedupeadas a una sola acción, porque mandan exactamente la misma
  tecla.

**Texto** (la herramienta de dibujo) tampoco está incluida: no tiene atajo de fábrica y
TradingView no deja asignarle uno personalizado, así que no hay nada que automatizar.

## Acciones incluidas

### Indicadores y dibujos (7) — con ícono oficial de la barra de herramientas

| Acción | Atajo |
|---|---|
| Línea de tendencia | `Alt+T` |
| Línea horizontal | `Alt+H` |
| Rayo horizontal | `Alt+J` |
| Línea vertical | `Alt+V` |
| Cruce de líneas | `Alt+C` |
| Retroceso de Fibonacci | `Alt+F` |
| Rectángulo | `Shift+Alt+R` |

### Gráfico (32)

| Acción | Atajo |
|---|---|
| Búsqueda rápida | `Ctrl+K` |
| Abrir indicadores | `/` |
| Abrir ventana de datos | `Alt+D` |
| Guardar diseño de gráfico | `Ctrl+S` |
| Cambiar entre sesiones | `Alt+Shift+E` |
| Mover gráfico 1 barra a la izquierda | `Izquierda` |
| Mover gráfico 1 barra a la derecha | `Derecha` |
| Aumentar | `Ctrl+Arriba` |
| Alejar | `Ctrl+Abajo` |
| Reproducir reproducción/pausa | `Shift+Abajo` |
| Reproducir avance | `Shift+Derecha` |
| Mover más a la izquierda | `Ctrl+Izquierda` |
| Mover más a la derecha | `Ctrl+Derecha` |
| Mover el gráfico a la primera barra | `Alt+Shift+Izquierda` |
| Mover el gráfico a la última barra | `Alt+Shift+Derecha` |
| Deshacer | `Ctrl+Z` |
| Repetir | `Ctrl+Y` |
| Cambiar entre gráficos en diseños de gráficos múltiples | `Tab` |
| Alternar maximización del gráfico | `Alt+Enter` |
| Añadir alerta | `Alt+A` |
| Ir a la fecha | `Alt+G` |
| Añadir nota de texto para el símbolo | `Alt+N` |
| Guardar la imagen del gráfico | `Alt+Ctrl+S` |
| Copiar la imagen del gráfico | `Shift+Ctrl+S` |
| Copiar el enlace a la imagen del gráfico | `Alt+S` |
| Restablecer visualización del gráfico | `Alt+R` |
| Escala de serie invertida | `Alt+I` |
| Habilitar/deshabilitar la escala de la serie logarítmica | `Alt+L` |
| Habilitar/deshabilitar la escala de series porcentuales | `Alt+P` |
| Añadir símbolo a la lista de seguimiento activa | `Alt+W` |
| Añadir símbolo a lista de seguimiento… | `Ctrl+Alt+W` |
| Modo pantalla completa | `Shift+F` |

### Trading (6)

| Acción | Atajo |
|---|---|
| Abrir/cerrar el ticket de órdenes | `Shift+T` |
| Cursar orden de compra | `Shift+B` |
| Cursar orden de venta | `Shift+S` |
| Cursar orden limitada de compra | `Shift+Alt+B` |
| Cursar orden limitada de venta | `Shift+Alt+S` |
| Abrir/cerrar DOM | `Shift+D` |

### Alertas (5)

| Acción | Atajo |
|---|---|
| Guardar cambios en el cuadro de diálogo Editar alerta | `Ctrl+Enter` |
| Alerta/evento anterior | `Arriba` |
| Seleccionar todas las alertas/eventos | `Ctrl+A` |
| Seleccionar alerta/evento anterior | `Shift+Arriba` |
| Eliminar alerta sin confirmación | `Shift+Retroceso` |

### Watchlist (1)

| Acción | Atajo |
|---|---|
| Cambiar la lista de seguimiento | `Shift+W` |

### Analizador (3)

| Acción | Atajo |
|---|---|
| Crear un nuevo análisis | `Shift+N` |
| Añadir nueva columna | `Shift+C` |
| Maximizar analizador | `Shift+M` |

## Cómo se obtuvieron los íconos

Ninguno de estos íconos está empaquetado en la app de escritorio de TradingView (se
confirmó con `dpkg -L tradingview`: el chart se renderiza en vivo desde la web, no hay
assets de herramientas en el paquete local). Se extrajeron **en vivo desde el DOM real**:

1. Se lanzó la app de escritorio con `--remote-debugging-port` (Chrome DevTools Protocol).
2. Vía WebSocket + `Runtime.evaluate` se leyó el DOM real de la barra de herramientas del
   chart (para las 7 de dibujo) y de la página oficial de atajos (para el resto, que trae su
   propio set de íconos por atajo, `class="icon-Hn8odmOy"`).
   Se extrajo el `outerHTML` del `<svg>` de cada ítem.
3. Cada SVG se recoloreó a blanco (`currentColor` → `#FFFFFF`), se rasterizó con `inkscape`
   y se compuso sobre el mismo fondo oscuro (`#1e1e23`) que usan los demás plugins de esta
   suite.
4. Las acciones que no tienen ícono propio en ningún lado de TradingView (34 de las 54)
   llevan un ícono generado con el texto del atajo, mismo estilo que
   [`opendeck-key-macro`](../opendeck-key-macro).

Los íconos son ilustraciones de **TradingView, Inc.**, usadas acá únicamente para
identificar visualmente cada atajo dentro de este plugin de interoperabilidad — sin
afiliación con TradingView. "TradingView" es marca de TradingView, Inc.

## Requisitos

- `ydotool` instalado y `ydotoold` corriendo (inyección de teclado a nivel kernel vía
  `/dev/uinput`, funciona igual en X11 y Wayland). Mismo requisito que
  [`opendeck-key-macro`](../opendeck-key-macro) — ver su README para el setup completo del
  daemon como servicio systemd de usuario.

## Compilar

```bash
just package
```

Genera `build/com.community.opendeck-tradingview.sdPlugin/` y el `.zip` instalable.

## Instalar

En OpenDeck: **Plugins → Install from file**, elegí el `.zip`. Después, arrastrá las
acciones que quieras usar del listado del plugin "TradingView" a las teclas que prefieras.
