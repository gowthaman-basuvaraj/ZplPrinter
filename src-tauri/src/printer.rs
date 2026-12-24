//! The emulated network printer: a TCP listener that accepts raw ZPL
//! (like port 9100 on a real Zebra printer), renders each label through
//! the built-in offline renderer (labelize) or the Labelary web service,
//! and optionally saves it to disk.

use std::{net::SocketAddr, path::PathBuf, time::SystemTime};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
    sync::watch,
};

use crate::{
    config::{self, Config, FileType, Renderer},
    AppState,
};

const LABELARY_URL: &str = "https://api.labelary.com/v1/printers";

/// Handle to a running listener; dropping the sender stops it.
pub struct Server {
    pub addr: SocketAddr,
    shutdown: watch::Sender<bool>,
}

impl Server {
    pub fn stop(self) {
        let _ = self.shutdown.send(true);
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub level: &'static str,
    pub message: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PrintedLabel {
    id: u64,
    /// PNG as a data: URL, ready to drop into an <img>.
    image: String,
    width_in: f64,
    height_in: f64,
    density: u8,
    renderer: Renderer,
    peer: Option<String>,
    saved_to: Option<String>,
    received_at: u64,
}

pub fn notify(app: &AppHandle, level: &'static str, message: impl Into<String>) {
    let message = message.into();
    match level {
        "error" => log::error!("{message}"),
        _ => log::info!("{message}"),
    }
    let _ = app.emit("notice", Notice { level, message });
}

pub async fn start(app: AppHandle, host: &str, port: u16) -> Result<Server, String> {
    let listener = TcpListener::bind((host, port))
        .await
        .map_err(|e| format!("Could not listen on {host}:{port}: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let (shutdown, mut shutdown_rx) = watch::channel(false);

    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((sock, peer)) => {
                        let app = app.clone();
                        let rx = shutdown_rx.clone();
                        tauri::async_runtime::spawn(handle_connection(app, sock, peer, rx));
                    }
                    Err(e) => notify(&app, "error", format!("Failed to accept connection: {e}")),
                },
                _ = shutdown_rx.changed() => break,
            }
        }
    });

    Ok(Server { addr, shutdown })
}

async fn handle_connection(
    app: AppHandle,
    mut sock: TcpStream,
    peer: SocketAddr,
    mut shutdown: watch::Receiver<bool>,
) {
    let (buffer_size, keep_alive) = {
        let state = app.state::<AppState>();
        let cfg = state.config.lock().unwrap();
        (cfg.buffer_size, cfg.keep_tcp_socket)
    };
    let mut buf = vec![0u8; buffer_size];
    let mut pending: Vec<u8> = Vec::new();

    loop {
        let n = tokio::select! {
            r = sock.read(&mut buf) => match r {
                Ok(n) => n,
                Err(e) => {
                    notify(&app, "error", format!("Connection from {peer} failed: {e}"));
                    break;
                }
            },
            _ = shutdown.changed() => return,
        };
        if n == 0 {
            break;
        }
        notify(&app, "info", format!("{n} bytes received from {peer}"));
        pending.extend_from_slice(&buf[..n]);

        let labels = take_complete_labels(&mut pending);
        let printed_any = !labels.is_empty();
        for zpl in labels {
            print_label(&app, zpl, Some(peer)).await;
        }

        // Most clients open a connection per job. Unless asked to keep the
        // socket (e.g. for socat serial bridges), hang up once a job is done.
        if !keep_alive && printed_any && is_blank(&pending) {
            break;
        }
    }

    // Client closed with an unterminated label still buffered.
    if contains_ci(&pending, b"^XA") {
        pending.extend_from_slice(b"^XZ");
        print_label(&app, pending, Some(peer)).await;
    }
}

/// Removes every complete `^XA ... ^XZ` label from the front of `pending`.
fn take_complete_labels(pending: &mut Vec<u8>) -> Vec<Vec<u8>> {
    let mut labels = Vec::new();
    while let Some(end) = find_ci(pending, b"^XZ") {
        let rest = pending.split_off(end + 3);
        let label = std::mem::replace(pending, rest);
        if !is_blank(&label[..label.len() - 3]) {
            labels.push(label);
        }
    }
    labels
}

fn find_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

fn contains_ci(haystack: &[u8], needle: &[u8]) -> bool {
    find_ci(haystack, needle).is_some()
}

fn is_blank(bytes: &[u8]) -> bool {
    bytes.iter().all(u8::is_ascii_whitespace)
}

/// Renders one label, shows it in the UI and saves it if configured.
pub async fn print_label(app: &AppHandle, zpl: Vec<u8>, peer: Option<SocketAddr>) {
    let state = app.state::<AppState>();
    let (cfg, id) = {
        let mut cfg = state.config.lock().unwrap();
        let id = cfg.counter;
        cfg.counter += 1;
        if let Err(e) = config::save(app, &cfg) {
            log::warn!("Could not persist label counter: {e}");
        }
        (cfg.clone(), id)
    };

    let png = match render(&state.http, &cfg, &zpl, Format::Png).await {
        Ok(png) => png,
        Err(e) => {
            notify(app, "error", format!("Label {id} could not be rendered: {e}"));
            return;
        }
    };

    let mut saved_to = None;
    if cfg.save_labels {
        let result = match cfg.file_type {
            FileType::Png => save_file(&cfg, id, &png),
            FileType::Pdf => match render(&state.http, &cfg, &zpl, Format::Pdf).await {
                Ok(pdf) => save_file(&cfg, id, &pdf),
                Err(e) => Err(e),
            },
        };
        match result {
            Ok(path) => saved_to = Some(path.display().to_string()),
            Err(e) => notify(app, "error", format!("Label {id} could not be saved: {e}")),
        }
    }

    let label = PrintedLabel {
        id,
        image: format!("data:image/png;base64,{}", BASE64.encode(&png)),
        width_in: cfg.width_in(),
        height_in: cfg.height_in(),
        density: cfg.density,
        renderer: cfg.renderer,
        peer: peer.map(|p| p.to_string()),
        saved_to,
        received_at: SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or_default(),
    };
    let _ = app.emit("label", label);
}

#[derive(Clone, Copy)]
enum Format {
    Png,
    Pdf,
}

async fn render(
    http: &reqwest::Client,
    cfg: &Config,
    zpl: &[u8],
    format: Format,
) -> Result<Vec<u8>, String> {
    match cfg.renderer {
        Renderer::Offline => {
            let (cfg, zpl) = (cfg.clone(), zpl.to_vec());
            // Rendering is CPU-bound; keep it off the async workers.
            tauri::async_runtime::spawn_blocking(move || render_offline(&cfg, &zpl, format))
                .await
                .map_err(|e| e.to_string())?
        }
        Renderer::Labelary => render_labelary(http, cfg, zpl, format).await,
    }
}

fn render_offline(cfg: &Config, zpl: &[u8], format: Format) -> Result<Vec<u8>, String> {
    let dpmm = f64::from(cfg.density);
    // Match Labelary's canvas: whole dots at the nominal dpi (8 dpmm = 203
    // dpi, so 4x6 in = 812x1218). labelize rounds partial dots up, so hand
    // it a size that is an exact number of dots.
    let dpi = match cfg.density {
        6 => 152.0,
        8 => 203.0,
        12 => 300.0,
        _ => 600.0,
    };
    let exact_mm = |inches: f64| (inches * dpi + 1e-9).floor() / dpmm;
    let options = labelize::RenderOptions {
        language: Some(labelize::Language::Zpl),
        width_mm: Some(exact_mm(cfg.width_in())),
        height_mm: Some(exact_mm(cfg.height_in())),
        dpmm: cfg.density.into(),
        // A thermal printer only prints black or white dots.
        antialias: false,
    };
    let rendered = match format {
        Format::Png => labelize::render_png(zpl, options),
        Format::Pdf => labelize::render_pdf(zpl, options),
    };
    rendered.map(|r| r.bytes).map_err(|e| format!("Offline renderer: {e}"))
}

async fn render_labelary(
    http: &reqwest::Client,
    cfg: &Config,
    zpl: &[u8],
    format: Format,
) -> Result<Vec<u8>, String> {
    let accept = match format {
        Format::Png => "image/png",
        Format::Pdf => "application/pdf",
    };
    let url = format!(
        "{LABELARY_URL}/{}dpmm/labels/{}x{}/0/",
        cfg.density,
        trim_float(cfg.width_in()),
        trim_float(cfg.height_in()),
    );
    let res = http
        .post(url)
        .header("Accept", accept)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(zpl.to_vec())
        .send()
        .await
        .map_err(|e| format!("Labelary request failed: {e}"))?;

    let status = res.status();
    let body = res.bytes().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        let msg = String::from_utf8_lossy(&body);
        return Err(format!("Labelary returned {status}: {}", msg.trim()));
    }
    Ok(body.to_vec())
}

fn save_file(cfg: &Config, id: u64, bytes: &[u8]) -> Result<PathBuf, String> {
    let dir = cfg.path.as_deref().ok_or("No save folder configured")?;
    let file = PathBuf::from(dir).join(format!("LBL{id:06}.{}", cfg.file_type.extension()));
    std::fs::write(&file, bytes).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(file)
}

fn trim_float(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_multiple_labels_and_keeps_remainder() {
        let mut buf = b"^XA^FDone^FS^XZ\r\n^xa^FDtwo^xz^XA^FDpart".to_vec();
        let labels = take_complete_labels(&mut buf);
        assert_eq!(labels, vec![b"^XA^FDone^FS^XZ".to_vec(), b"\r\n^xa^FDtwo^xz".to_vec()]);
        assert_eq!(buf, b"^XA^FDpart");
    }

    #[test]
    fn ignores_empty_segments() {
        let mut buf = b"  ^XZ\n".to_vec();
        assert!(take_complete_labels(&mut buf).is_empty());
        assert!(is_blank(&buf));
    }

    #[test]
    fn renders_offline_png_and_pdf() {
        let cfg = Config::default();
        let zpl = b"^XA^FO50,50^A0N,50,50^FDHello^FS^FO50,150^BCN,100^FD12345^FS^XZ";
        let png = render_offline(&cfg, zpl, Format::Png).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        // 4x6 in at 8 dpmm is 812x1218 dots; width/height sit in the IHDR chunk.
        let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
        assert_eq!((w, h), (812, 1218));
        let pdf = render_offline(&cfg, zpl, Format::Pdf).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
    }

    #[test]
    fn formats_label_size() {
        assert_eq!(trim_float(4.0), "4");
        assert_eq!(trim_float(100.0 / 25.4), "3.937");
    }
}
