use nle_core::{ColorGrade, EditorEngine, KeyEvent, resolve_shortcut, shortcut_catalog};
use serde::Deserialize;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::ExitCode;

const UI_HTML: &str = include_str!("ui.html");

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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut port = 8787_u16;
    let mut status_only = false;

    let mut idx = 0_usize;
    while idx < args.len() {
        match args[idx].as_str() {
            "--port" => {
                idx += 1;
                if let Some(val) = args.get(idx) {
                    if let Ok(p) = val.parse::<u16>() {
                        port = p;
                    }
                }
            }
            "--status" => status_only = true,
            "--help" | "-h" => {
                println!("resolve-rs [--port <PORT>] [--status]");
                return ExitCode::SUCCESS;
            }
            _ => {}
        }
        idx += 1;
    }

    let mut engine = match EditorEngine::new_demo() {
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

    let addr = format!("127.0.0.1:{port}");
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(err) => {
            eprintln!("failed to bind {addr}: {err}");
            return ExitCode::FAILURE;
        }
    };
    println!("resolve-rs studio running at http://{addr}");

    for stream in listener.incoming().flatten() {
        let _ = handle_connection(stream, &mut engine);
    }

    ExitCode::SUCCESS
}

fn handle_connection(mut stream: TcpStream, engine: &mut EditorEngine) -> std::io::Result<()> {
    let mut buf = vec![0_u8; 65536];
    let n = stream.read(&mut buf)?;
    if n == 0 {
        return Ok(());
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    let body = req.split("\r\n\r\n").nth(1).unwrap_or("");

    match (method, path) {
        ("GET", "/") => send_response(&mut stream, "200 OK", "text/html; charset=utf-8", UI_HTML),
        ("GET", "/api/state") => send_json(&mut stream, "200 OK", &engine.snapshot()),
        ("GET", "/api/shortcuts") => send_json(&mut stream, "200 OK", &shortcut_catalog()),
        ("GET", "/api/project") => {
            let body = engine.export_project_json().unwrap_or_else(|_| "{}".to_owned());
            send_response(&mut stream, "200 OK", "application/json", &body)
        }
        ("POST", "/api/key") => {
            if let Ok(evt) = serde_json::from_str::<KeyEvent>(body) {
                if let Some(action) = resolve_shortcut(&evt) {
                    engine.apply_action(action);
                }
            }
            send_json(&mut stream, "200 OK", &engine.snapshot())
        }
        ("POST", "/api/playhead") => {
            if let Ok(req) = serde_json::from_str::<PlayheadReq>(body) {
                engine.set_playhead(req.frame);
            }
            send_json(&mut stream, "200 OK", &engine.snapshot())
        }
        ("POST", "/api/select") => {
            if let Ok(req) = serde_json::from_str::<SelectReq>(body) {
                engine.select_clip(req.clip_id);
            }
            send_json(&mut stream, "200 OK", &engine.snapshot())
        }
        ("POST", "/api/grade") => {
            if let Ok(grade) = serde_json::from_str::<ColorGrade>(body) {
                engine.update_selected_grade(grade);
            }
            send_json(&mut stream, "200 OK", &engine.snapshot())
        }
        ("POST", "/api/tick") => {
            if let Ok(req) = serde_json::from_str::<TickReq>(body) {
                engine.tick(req.frames);
            }
            send_json(&mut stream, "200 OK", &engine.snapshot())
        }
        ("POST", "/api/trim") => {
            if let Ok(req) = serde_json::from_str::<TrimReq>(body) {
                engine.trim_clip(req.clip_id, &req.edge, req.delta);
            }
            send_json(&mut stream, "200 OK", &engine.snapshot())
        }
        ("POST", "/api/move") => {
            if let Ok(req) = serde_json::from_str::<MoveReq>(body) {
                engine.move_clip(req.clip_id, req.start_frame, req.track_id);
            }
            send_json(&mut stream, "200 OK", &engine.snapshot())
        }
        ("POST", "/api/track") => {
            if let Ok(req) = serde_json::from_str::<TrackReq>(body) {
                match req.op.as_str() {
                    "mute" => {
                        engine.toggle_track_mute(req.track_id);
                    }
                    "lock" => {
                        engine.toggle_track_lock(req.track_id);
                    }
                    _ => {}
                }
            }
            send_json(&mut stream, "200 OK", &engine.snapshot())
        }
        ("POST", "/api/append") => {
            if let Ok(req) = serde_json::from_str::<AppendReq>(body) {
                engine.append_media_asset(req.asset_id, req.track_id, req.start_frame);
            }
            send_json(&mut stream, "200 OK", &engine.snapshot())
        }
        ("POST", "/api/project") => {
            let _ = engine.import_project_json(body);
            send_json(&mut stream, "200 OK", &engine.snapshot())
        }
        _ => send_response(&mut stream, "404 Not Found", "text/plain", "not found"),
    }
}

fn send_json<T: serde::Serialize>(
    stream: &mut TcpStream,
    status: &str,
    payload: &T,
) -> std::io::Result<()> {
    let body = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_owned());
    send_response(stream, status, "application/json", &body)
}

fn send_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(resp.as_bytes())
}
