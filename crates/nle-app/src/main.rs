//! PrismLab web/API server (`nle-app`): a bounded, localhost-only async HTTP/1.1 server built on
//! `tokio` + `httparse`. Enforces header/body limits, read/write timeouts, and a concurrency cap.

use nle_core::{ColorGrade, EditorEngine, KeyEvent, resolve_shortcut, shortcut_catalog};
use serde::Deserialize;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};
use tokio::time::timeout;

const UI_HTML: &str = include_str!("ui.html");
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_CONCURRENT: usize = 32;
const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
struct PlayheadReq {
    frame: i64,
}

#[derive(Deserialize)]
struct SelectReq {
    clip_id: Option<u64>,
}

#[derive(Deserialize)]
struct TickReq {
    frames: i64,
}

#[derive(Deserialize)]
struct TrimReq {
    clip_id: u64,
    edge: String,
    delta: i64,
}

#[derive(Deserialize)]
struct MoveReq {
    clip_id: u64,
    start_frame: i64,
    track_id: Option<u64>,
}

#[derive(Deserialize)]
struct TrackReq {
    track_id: u64,
    op: String,
}

#[derive(Deserialize)]
struct AppendReq {
    asset_id: u64,
    track_id: u64,
    start_frame: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
struct ServerConfig {
    io_timeout: Duration,
    max_body_bytes: usize,
    max_header_bytes: usize,
    max_concurrent: usize,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            io_timeout: DEFAULT_IO_TIMEOUT,
            max_body_bytes: MAX_BODY_BYTES,
            max_header_bytes: MAX_HEADER_BYTES,
            max_concurrent: MAX_CONCURRENT,
        }
    }
}

struct AppState {
    engine: Mutex<EditorEngine>,
    config: ServerConfig,
}

#[derive(Debug)]
struct Request {
    method: String,
    path: String,
    body: Vec<u8>,
}

#[derive(Debug)]
struct HttpResponse {
    status: u16,
    content_type: String,
    extra_headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpResponse {
    fn text(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: content_type.to_owned(),
            extra_headers: Vec::new(),
            body: body.into(),
        }
    }

    fn json<T: serde::Serialize>(status: u16, payload: &T) -> Self {
        match serde_json::to_vec(payload) {
            Ok(body) => Self::text(status, "application/json", body),
            Err(_) => Self::text(500, "text/plain; charset=utf-8", "serialization error"),
        }
    }

    fn with_header(mut self, name: &str, value: &str) -> Self {
        self.extra_headers.push((name.to_owned(), value.to_owned()));
        self
    }

    fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.body.len() + 256);
        out.extend_from_slice(
            format!(
                "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n",
                self.status,
                reason_phrase(self.status),
                self.content_type,
                self.body.len()
            )
            .as_bytes(),
        );
        for (name, value) in &self.extra_headers {
            out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
        }
        out.extend_from_slice(b"X-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n");
        out.extend_from_slice(&self.body);
        out
    }
}

const fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

#[derive(Debug)]
enum RequestError {
    BadRequest(&'static str),
    HeadersTooLarge,
    PayloadTooLarge,
    Timeout,
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

/// Reads and parses exactly one HTTP/1.x request from `stream` using `httparse`.
/// Returns `Ok(None)` when the peer closed the connection before sending anything.
async fn read_request(
    stream: &mut TcpStream,
    cfg: &ServerConfig,
) -> Result<Option<Request>, RequestError> {
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    let header_end = loop {
        if let Some(end) = find_header_end(&buf) {
            break end;
        }
        if buf.len() > cfg.max_header_bytes {
            return Err(RequestError::HeadersTooLarge);
        }
        let mut chunk = [0_u8; 4096];
        match timeout(cfg.io_timeout, stream.read(&mut chunk)).await {
            Err(_) => return Err(RequestError::Timeout),
            Ok(Err(_)) => return Err(RequestError::BadRequest("failed to read request")),
            Ok(Ok(0)) => {
                return if buf.is_empty() {
                    Ok(None)
                } else {
                    Err(RequestError::BadRequest(
                        "connection closed before request headers completed",
                    ))
                };
            }
            Ok(Ok(n)) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    if header_end > cfg.max_header_bytes {
        return Err(RequestError::HeadersTooLarge);
    }

    let (method, path, content_length) = {
        let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
        let mut parsed = httparse::Request::new(&mut headers);
        match parsed.parse(&buf[..header_end]) {
            Ok(httparse::Status::Complete(_)) => {}
            Ok(httparse::Status::Partial) => {
                return Err(RequestError::BadRequest("incomplete request head"));
            }
            Err(httparse::Error::TooManyHeaders) => return Err(RequestError::HeadersTooLarge),
            Err(_) => return Err(RequestError::BadRequest("malformed HTTP request")),
        }
        match parsed.version {
            Some(0 | 1) => {}
            _ => return Err(RequestError::BadRequest("unsupported HTTP version")),
        }
        let method = parsed
            .method
            .ok_or(RequestError::BadRequest("missing HTTP method"))?
            .to_ascii_uppercase();
        let raw_path = parsed
            .path
            .ok_or(RequestError::BadRequest("missing request path"))?;
        if !raw_path.starts_with('/') {
            return Err(RequestError::BadRequest("request path must start with '/'"));
        }
        let path = raw_path.split('?').next().unwrap_or(raw_path).to_owned();

        let mut content_length = 0_u64;
        for header in parsed.headers.iter() {
            if header.name.eq_ignore_ascii_case("transfer-encoding") {
                return Err(RequestError::BadRequest(
                    "Transfer-Encoding is not supported; send Content-Length",
                ));
            }
            if header.name.eq_ignore_ascii_case("content-length") {
                let text = std::str::from_utf8(header.value)
                    .map_err(|_| RequestError::BadRequest("invalid Content-Length"))?
                    .trim();
                content_length = text
                    .parse::<u64>()
                    .map_err(|_| RequestError::BadRequest("invalid Content-Length"))?;
            }
        }
        (method, path, content_length)
    };

    if content_length > cfg.max_body_bytes as u64 {
        return Err(RequestError::PayloadTooLarge);
    }
    let content_length = content_length as usize;
    let mut body = buf[header_end..].to_vec();
    if body.len() > content_length {
        body.truncate(content_length);
    }
    while body.len() < content_length {
        let want = (content_length - body.len()).min(8192);
        let mut chunk = [0_u8; 8192];
        match timeout(cfg.io_timeout, stream.read(&mut chunk[..want])).await {
            Err(_) => return Err(RequestError::Timeout),
            Ok(Err(_)) => return Err(RequestError::BadRequest("failed to read request body")),
            Ok(Ok(0)) => {
                return Err(RequestError::BadRequest(
                    "connection closed before request body completed",
                ));
            }
            Ok(Ok(n)) => body.extend_from_slice(&chunk[..n]),
        }
    }
    Ok(Some(Request { method, path, body }))
}

fn parse_body<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, HttpResponse> {
    serde_json::from_slice::<T>(body).map_err(|err| {
        HttpResponse::text(
            400,
            "text/plain; charset=utf-8",
            format!("invalid JSON body: {err}"),
        )
    })
}

const ROUTES: [&str; 13] = [
    "/",
    "/api/state",
    "/api/shortcuts",
    "/api/project",
    "/api/key",
    "/api/playhead",
    "/api/select",
    "/api/grade",
    "/api/tick",
    "/api/trim",
    "/api/move",
    "/api/track",
    "/api/append",
];

fn route_allows_get(path: &str) -> bool {
    matches!(path, "/" | "/api/state" | "/api/shortcuts" | "/api/project")
}

fn route_allows_post(path: &str) -> bool {
    matches!(
        path,
        "/api/project"
            | "/api/key"
            | "/api/playhead"
            | "/api/select"
            | "/api/grade"
            | "/api/tick"
            | "/api/trim"
            | "/api/move"
            | "/api/track"
            | "/api/append"
    )
}

async fn route(state: &AppState, req: &Request) -> HttpResponse {
    let method = req.method.as_str();
    let path = req.path.as_str();
    if !ROUTES.contains(&path) {
        return HttpResponse::text(404, "text/plain; charset=utf-8", "not found");
    }
    let allowed = if method == "GET" {
        route_allows_get(path)
    } else if method == "POST" {
        route_allows_post(path)
    } else {
        return HttpResponse::text(405, "text/plain; charset=utf-8", "method not allowed")
            .with_header(
                "Allow",
                if route_allows_get(path) {
                    "GET"
                } else {
                    "POST"
                },
            );
    };
    if !allowed {
        let allow = if route_allows_get(path) && route_allows_post(path) {
            "GET, POST"
        } else if route_allows_get(path) {
            "GET"
        } else {
            "POST"
        };
        return HttpResponse::text(405, "text/plain; charset=utf-8", "method not allowed")
            .with_header("Allow", allow);
    }

    match (method, path) {
        ("GET", "/") => {
            HttpResponse::text(200, "text/html; charset=utf-8", UI_HTML.as_bytes().to_vec())
        }
        ("GET", "/api/state") => {
            let engine = state.engine.lock().await;
            HttpResponse::json(200, &engine.snapshot())
        }
        ("GET", "/api/shortcuts") => HttpResponse::json(200, &shortcut_catalog()),
        ("GET", "/api/project") => {
            let engine = state.engine.lock().await;
            match engine.export_project_json() {
                Ok(body) => HttpResponse::text(200, "application/json", body),
                Err(err) => HttpResponse::text(
                    500,
                    "text/plain; charset=utf-8",
                    format!("export error: {err}"),
                ),
            }
        }
        ("POST", "/api/project") => {
            let text = match std::str::from_utf8(&req.body) {
                Ok(t) => t,
                Err(_) => {
                    return HttpResponse::text(
                        400,
                        "text/plain; charset=utf-8",
                        "project body is not UTF-8",
                    );
                }
            };
            let mut engine = state.engine.lock().await;
            if let Err(err) = engine.import_project_json(text) {
                return HttpResponse::text(
                    400,
                    "text/plain; charset=utf-8",
                    format!("invalid project: {err}"),
                );
            }
            HttpResponse::json(200, &engine.snapshot())
        }
        ("POST", "/api/key") => {
            let evt: KeyEvent = match parse_body(&req.body) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            let mut engine = state.engine.lock().await;
            if let Some(action) = resolve_shortcut(&evt) {
                engine.apply_action(action);
            }
            HttpResponse::json(200, &engine.snapshot())
        }
        ("POST", "/api/playhead") => {
            let body: PlayheadReq = match parse_body(&req.body) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            let mut engine = state.engine.lock().await;
            engine.set_playhead(body.frame);
            HttpResponse::json(200, &engine.snapshot())
        }
        ("POST", "/api/select") => {
            let body: SelectReq = match parse_body(&req.body) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            let mut engine = state.engine.lock().await;
            engine.select_clip(body.clip_id);
            HttpResponse::json(200, &engine.snapshot())
        }
        ("POST", "/api/grade") => {
            let grade: ColorGrade = match parse_body(&req.body) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            let mut engine = state.engine.lock().await;
            engine.update_selected_grade(grade);
            HttpResponse::json(200, &engine.snapshot())
        }
        ("POST", "/api/tick") => {
            let body: TickReq = match parse_body(&req.body) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            let mut engine = state.engine.lock().await;
            engine.tick(body.frames);
            HttpResponse::json(200, &engine.snapshot())
        }
        ("POST", "/api/trim") => {
            let body: TrimReq = match parse_body(&req.body) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            let mut engine = state.engine.lock().await;
            engine.trim_clip(body.clip_id, &body.edge, body.delta);
            HttpResponse::json(200, &engine.snapshot())
        }
        ("POST", "/api/move") => {
            let body: MoveReq = match parse_body(&req.body) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            let mut engine = state.engine.lock().await;
            engine.move_clip(body.clip_id, body.start_frame, body.track_id);
            HttpResponse::json(200, &engine.snapshot())
        }
        ("POST", "/api/track") => {
            let body: TrackReq = match parse_body(&req.body) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            let mut engine = state.engine.lock().await;
            match body.op.as_str() {
                "mute" => {
                    engine.toggle_track_mute(body.track_id);
                }
                "lock" => {
                    engine.toggle_track_lock(body.track_id);
                }
                other => {
                    return HttpResponse::text(
                        400,
                        "text/plain; charset=utf-8",
                        format!("unknown track op '{other}'"),
                    );
                }
            }
            HttpResponse::json(200, &engine.snapshot())
        }
        ("POST", "/api/append") => {
            let body: AppendReq = match parse_body(&req.body) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            let mut engine = state.engine.lock().await;
            engine.append_media_asset(body.asset_id, body.track_id, body.start_frame);
            HttpResponse::json(200, &engine.snapshot())
        }
        _ => HttpResponse::text(404, "text/plain; charset=utf-8", "not found"),
    }
}

async fn write_response(
    stream: &mut TcpStream,
    response: &HttpResponse,
    io_timeout: Duration,
) -> std::io::Result<()> {
    let bytes = response.to_bytes();
    match timeout(io_timeout, stream.write_all(&bytes)).await {
        Ok(result) => result,
        Err(_) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "response write timed out",
        )),
    }
}

fn error_response(err: &RequestError) -> HttpResponse {
    match err {
        RequestError::BadRequest(msg) => HttpResponse::text(400, "text/plain; charset=utf-8", *msg),
        RequestError::HeadersTooLarge => HttpResponse::text(
            431,
            "text/plain; charset=utf-8",
            "request headers too large",
        ),
        RequestError::PayloadTooLarge => {
            HttpResponse::text(413, "text/plain; charset=utf-8", "request body too large")
        }
        RequestError::Timeout => {
            HttpResponse::text(408, "text/plain; charset=utf-8", "request timed out")
        }
    }
}

async fn handle_connection(
    mut stream: TcpStream,
    state: Arc<AppState>,
    _permit: OwnedSemaphorePermit,
) {
    let cfg = state.config;
    let response = match read_request(&mut stream, &cfg).await {
        Ok(Some(request)) => route(&state, &request).await,
        Ok(None) => return,
        Err(err) => error_response(&err),
    };
    let _ = write_response(&mut stream, &response, cfg.io_timeout).await;
}

async fn run_server(listener: TcpListener, engine: EditorEngine, config: ServerConfig) {
    let semaphore = Arc::new(Semaphore::new(config.max_concurrent.max(1)));
    let state = Arc::new(AppState {
        engine: Mutex::new(engine),
        config,
    });
    loop {
        let Ok((stream, _peer)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(10)).await;
            continue;
        };
        match Arc::clone(&semaphore).try_acquire_owned() {
            Ok(permit) => {
                let state = Arc::clone(&state);
                tokio::spawn(async move {
                    handle_connection(stream, state, permit).await;
                });
            }
            Err(_) => {
                tokio::spawn(async move {
                    let mut stream = stream;
                    let busy = HttpResponse::text(503, "text/plain; charset=utf-8", "server busy");
                    let _ = timeout(
                        Duration::from_secs(1),
                        write_response(&mut stream, &busy, Duration::from_secs(1)),
                    )
                    .await;
                });
            }
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut port = 8787_u16;
    let mut status_only = false;

    let mut idx = 0_usize;
    while idx < args.len() {
        match args[idx].as_str() {
            "--port" => {
                idx += 1;
                if let Some(val) = args.get(idx)
                    && let Ok(p) = val.parse::<u16>()
                {
                    port = p;
                }
            }
            "--status" => status_only = true,
            "--help" | "-h" => {
                println!("prismlab-app (nle-app) [--port <PORT>] [--status]");
                return ExitCode::SUCCESS;
            }
            _ => {}
        }
        idx += 1;
    }

    let engine = match EditorEngine::new_demo() {
        Ok(e) => e,
        Err(err) => {
            eprintln!("startup error: {err}");
            return ExitCode::FAILURE;
        }
    };

    if status_only {
        if let Ok(json) = serde_json::to_string_pretty(&engine.snapshot()) {
            println!("{json}");
        }
        return ExitCode::SUCCESS;
    }

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = match TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(err) => {
            eprintln!("failed to bind {addr}: {err}");
            return ExitCode::FAILURE;
        }
    };
    println!("PrismLab web studio running at http://{addr} (localhost only)");
    run_server(listener, engine, ServerConfig::default()).await;
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn spawn_test_server(
        config: ServerConfig,
    ) -> std::io::Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let engine = EditorEngine::new_demo().map_err(std::io::Error::other)?;
        let handle = tokio::spawn(run_server(listener, engine, config));
        Ok((addr, handle))
    }

    async fn send_raw(addr: SocketAddr, request: &[u8]) -> std::io::Result<String> {
        let mut stream = TcpStream::connect(addr).await?;
        stream.write_all(request).await?;
        let mut out = Vec::new();
        stream.read_to_end(&mut out).await?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn split_body(response: &str) -> &str {
        response.split("\r\n\r\n").nth(1).unwrap_or("")
    }

    #[tokio::test]
    async fn serves_ui_state_and_shortcuts() -> Result<(), Box<dyn std::error::Error>> {
        let (addr, handle) = spawn_test_server(ServerConfig::default()).await?;
        let ui = send_raw(addr, b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").await?;
        assert!(ui.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(ui.contains("Content-Type: text/html; charset=utf-8"));
        assert!(ui.contains("Connection: close"));
        assert!(ui.contains("PrismLab"));

        let state = send_raw(addr, b"GET /api/state HTTP/1.1\r\nHost: localhost\r\n\r\n").await?;
        assert!(state.starts_with("HTTP/1.1 200 OK\r\n"));
        let json: serde_json::Value = serde_json::from_str(split_body(&state))?;
        assert!(json.get("revision").is_some());
        assert!(json.get("project").is_some());

        let shortcuts = send_raw(
            addr,
            b"GET /api/shortcuts HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await?;
        let catalog: serde_json::Value = serde_json::from_str(split_body(&shortcuts))?;
        assert!(catalog.as_array().is_some_and(|a| !a.is_empty()));

        let project = send_raw(
            addr,
            b"GET /api/project HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await?;
        let project_json: serde_json::Value = serde_json::from_str(split_body(&project))?;
        assert!(project_json.get("timeline").is_some());
        handle.abort();
        Ok(())
    }

    #[tokio::test]
    async fn post_playhead_updates_state_and_errors_are_structured()
    -> Result<(), Box<dyn std::error::Error>> {
        let (addr, handle) = spawn_test_server(ServerConfig::default()).await?;
        let req = b"POST /api/playhead HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 12\r\n\r\n{\"frame\":42}";
        let resp = send_raw(addr, req).await?;
        assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"));
        let json: serde_json::Value = serde_json::from_str(split_body(&resp))?;
        assert_eq!(json["project"]["timeline"]["playhead_frame"], 42);

        // Invalid JSON body -> 400.
        let bad =
            b"POST /api/playhead HTTP/1.1\r\nHost: localhost\r\nContent-Length: 7\r\n\r\nnotjson";
        let resp = send_raw(addr, bad).await?;
        assert!(resp.starts_with("HTTP/1.1 400 Bad Request\r\n"));

        // Unknown path -> 404.
        let missing = send_raw(
            addr,
            b"GET /does-not-exist HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await?;
        assert!(missing.starts_with("HTTP/1.1 404 Not Found\r\n"));

        // Wrong method -> 405 with Allow header.
        let wrong = send_raw(
            addr,
            b"GET /api/playhead HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await?;
        assert!(wrong.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"));
        assert!(wrong.contains("Allow: POST\r\n"));

        // Malformed request line -> 400.
        let garbage = send_raw(addr, b"NOT-HTTP\r\n\r\n").await?;
        assert!(garbage.starts_with("HTTP/1.1 400 Bad Request\r\n"));
        handle.abort();
        Ok(())
    }

    #[tokio::test]
    async fn enforces_body_and_header_limits() -> Result<(), Box<dyn std::error::Error>> {
        let (addr, handle) = spawn_test_server(ServerConfig::default()).await?;
        // Content-Length above the 2 MiB limit -> 413 immediately.
        let big =
            b"POST /api/playhead HTTP/1.1\r\nHost: localhost\r\nContent-Length: 999999999\r\n\r\n";
        let resp = send_raw(addr, big).await?;
        assert!(resp.starts_with("HTTP/1.1 413 Payload Too Large\r\n"));

        // Header block above 16 KiB -> 431.
        let mut huge = b"GET / HTTP/1.1\r\nHost: localhost\r\nX-Pad: ".to_vec();
        huge.extend(std::iter::repeat_n(b'a', MAX_HEADER_BYTES + 64));
        huge.extend_from_slice(b"\r\n\r\n");
        let resp = send_raw(addr, &huge).await?;
        assert!(resp.starts_with("HTTP/1.1 431 Request Header Fields Too Large\r\n"));

        // Chunked transfer encoding is rejected explicitly.
        let chunked = b"POST /api/playhead HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
        let resp = send_raw(addr, chunked).await?;
        assert!(resp.starts_with("HTTP/1.1 400 Bad Request\r\n"));
        handle.abort();
        Ok(())
    }

    #[tokio::test]
    async fn slow_client_times_out_with_408() -> Result<(), Box<dyn std::error::Error>> {
        let config = ServerConfig {
            io_timeout: Duration::from_millis(120),
            ..ServerConfig::default()
        };
        let (addr, handle) = spawn_test_server(config).await?;
        let mut stream = TcpStream::connect(addr).await?;
        // Partial headers with no terminator: server must time out and answer 408.
        stream.write_all(b"GET / HTTP/1.1\r\nHost: local").await?;
        let mut out = Vec::new();
        stream.read_to_end(&mut out).await?;
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.starts_with("HTTP/1.1 408 Request Timeout\r\n"),
            "got: {text}"
        );
        handle.abort();
        Ok(())
    }

    #[tokio::test]
    async fn handles_concurrent_clients_and_key_route() -> Result<(), Box<dyn std::error::Error>> {
        let (addr, handle) = spawn_test_server(ServerConfig::default()).await?;
        let mut tasks = Vec::new();
        for i in 0..8_i64 {
            tasks.push(tokio::spawn(async move {
                let body = format!("{{\"frame\":{i}}}");
                let req = format!(
                    "POST /api/playhead HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                send_raw(addr, req.as_bytes()).await
            }));
        }
        for task in tasks {
            let resp = task.await??;
            assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"));
        }
        // Key route accepts a KeyEvent JSON and returns a snapshot.
        let body = r#"{"key":"k","ctrl":false,"shift":false,"alt":false}"#;
        let req = format!(
            "POST /api/key HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let resp = send_raw(addr, req.as_bytes()).await?;
        assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"));
        handle.abort();
        Ok(())
    }
}
