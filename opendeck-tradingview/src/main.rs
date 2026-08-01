use openaction::*;
use std::process::{Command, exit};

#[cfg(not(target_os = "windows"))]
use tokio::signal::unix::{SignalKind, signal};

/// Atajos oficiales de fábrica de TradingView, confirmados leyendo completa
/// https://www.tradingview.com/support/shortcuts/ (vía CDP, WebFetch no renderiza esa
/// página). Solo se incluyen combos fijos reales — se excluyen alternativas por mouse
/// (clic/arrastre/rueda) y gestos de un solo modificador, que no se pueden automatizar por
/// teclado. TradingView no permite asignar atajos personalizados: esta lista es el límite
/// real de lo que se puede automatizar. Algunas acciones de secciones distintas (Watchlist,
/// Analizador, Alertas) comparten el mismo combo físico según qué panel esté enfocado en la
/// app — se dedupean acá porque mandan exactamente la misma tecla.
fn shortcut_combo(action: &str) -> Option<&'static str> {
    match action {
        // Indicadores y dibujos
        "trendline" => Some("alt+t"),
        "horizontal" => Some("alt+h"),
        "horizontalray" => Some("alt+j"),
        "vertical" => Some("alt+v"),
        "cross" => Some("alt+c"),
        "fib" => Some("alt+f"),
        "rectangle" => Some("shift+alt+r"),
        // Gráfico
        "busqueda_rapida" => Some("ctrl+k"),
        "abrir_indicadores" => Some("/"),
        "abrir_ventana_de_datos" => Some("alt+d"),
        "guardar_diseno_de_grafico" => Some("ctrl+s"),
        "cambiar_entre_sesiones" => Some("alt+shift+e"),
        "mover_grafico_1_barra_a_la_izquierda" => Some("Left"),
        "mover_grafico_1_barra_a_la_derecha" => Some("Right"),
        "aumentar" => Some("ctrl+Up"),
        "alejar" => Some("ctrl+Down"),
        "reproducir_reproduccion_pausa" => Some("shift+Down"),
        "reproducir_avance" => Some("shift+Right"),
        "mover_mas_a_la_izquierda" => Some("ctrl+Left"),
        "mover_mas_a_la_derecha" => Some("ctrl+Right"),
        "mover_el_grafico_a_la_primera_barra" => Some("alt+shift+Left"),
        "mover_el_grafico_a_la_ultima_barra" => Some("alt+shift+Right"),
        "deshacer" => Some("ctrl+z"),
        "repetir" => Some("ctrl+y"),
        "cambiar_entre_graficos_en_disenos_de_gra" => Some("Tab"),
        "alternar_maximizacion_del_grafico" => Some("alt+Return"),
        "anadir_alerta" => Some("alt+a"),
        "ir_a_la_fecha" => Some("alt+g"),
        "anadir_nota_de_texto_para_el_simbolo" => Some("alt+n"),
        "guardar_la_imagen_del_grafico" => Some("alt+ctrl+s"),
        "copiar_la_imagen_del_grafico" => Some("shift+ctrl+s"),
        "copiar_el_enlace_a_la_imagen_del_grafico" => Some("alt+s"),
        "restablecer_visualizacion_del_grafico" => Some("alt+r"),
        "escala_de_serie_invertida" => Some("alt+i"),
        "habilitar_deshabilitar_la_escala_de_la_s" => Some("alt+l"),
        "habilitar_deshabilitar_la_escala_de_seri" => Some("alt+p"),
        "anadir_simbolo_a_la_lista_de_seguimiento" => Some("alt+w"),
        "anadir_simbolo_a_lista_de_seguimiento" => Some("ctrl+alt+w"),
        "modo_pantalla_completa" => Some("shift+f"),
        // Trading
        "abrir_cerrar_el_ticket_de_ordenes" => Some("shift+t"),
        "cursar_orden_de_compra" => Some("shift+b"),
        "cursar_orden_de_venta" => Some("shift+s"),
        "cursar_orden_limitada_de_compra" => Some("shift+alt+b"),
        "cursar_orden_limitada_de_venta" => Some("shift+alt+s"),
        "abrir_cerrar_dom" => Some("shift+d"),
        // Alertas
        "guardar_cambios_en_el_cuadro_de_dialogo_" => Some("ctrl+Return"),
        "alerta_evento_anterior" => Some("Up"),
        "seleccionar_todas_las_alertas_eventos" => Some("ctrl+a"),
        "seleccionar_alerta_evento_anterior" => Some("shift+Up"),
        "eliminar_alerta_sin_confirmacion" => Some("shift+Backspace"),
        // Watchlist / Analizador
        "cambiar_la_lista_de_seguimiento" => Some("shift+w"),
        "crear_un_nuevo_analisis" => Some("shift+n"),
        "anadir_nueva_columna" => Some("shift+c"),
        "maximizar_analizador" => Some("shift+m"),
        _ => None,
    }
}

/// Simula el atajo vía ydotool. Requiere ydotoold corriendo; si no está, solo lo logueamos.
async fn send_shortcut(combo: &str) {
    if let Err(e) = Command::new("ydotool").arg("key").arg(combo).spawn() {
        log::warn!("No pude simular el atajo '{combo}': ¿está instalado ydotool? Error: {e}");
    }
}

struct GlobalEventHandler {}
impl openaction::GlobalEventHandler for GlobalEventHandler {}

struct ActionEventHandler {}
impl openaction::ActionEventHandler for ActionEventHandler {
    async fn key_down(&self, event: KeyEvent, _outbound: &mut OutboundEventManager) -> EventHandlerResult {
        let action = event.action.rsplit('.').next().unwrap_or("");
        if let Some(combo) = shortcut_combo(action) {
            send_shortcut(combo).await;
        }
        Ok(())
    }
}

async fn connect() {
    if let Err(error) = init_plugin(GlobalEventHandler {}, ActionEventHandler {}).await {
        log::error!("Failed to initialize plugin: {}", error);
        exit(1);
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn sigterm() -> Result<(), Box<dyn std::error::Error>> {
    let mut sig = signal(SignalKind::terminate())?;
    sig.recv().await;
    Ok(())
}

#[cfg(target_os = "windows")]
async fn sigterm() -> Result<(), Box<dyn std::error::Error>> {
    std::future::pending::<()>().await;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    simplelog::TermLogger::init(
        simplelog::LevelFilter::Info,
        simplelog::Config::default(),
        simplelog::TerminalMode::Stdout,
        simplelog::ColorChoice::Never,
    )
    .unwrap();

    tokio::select! {
        _ = connect() => {},
        _ = sigterm() => {},
    }

    log::info!("Shutting down");
    Ok(())
}
