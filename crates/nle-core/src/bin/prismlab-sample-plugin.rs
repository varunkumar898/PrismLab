//! Sample process-isolated PrismLab plugin worker used by tests and as a template for
//! third-party workers. Reads one JSON request line on stdin and writes one JSON response line.
//! Supported ops: echo, pixel, invert, sleep, crash, fail.

use nle_core::plugins::{PluginRequest, PluginResponse, base64_decode, base64_encode};
use std::io::{self, BufRead, Write};
use std::time::Duration;

fn respond(response: &PluginResponse) -> i32 {
    match serde_json::to_string(response) {
        Ok(text) => {
            let stdout = io::stdout();
            let mut lock = stdout.lock();
            if writeln!(lock, "{text}").is_err() || lock.flush().is_err() {
                return 1;
            }
            0
        }
        Err(_) => 1,
    }
}

fn fail(message: &str) -> i32 {
    respond(&PluginResponse {
        ok: false,
        error: Some(message.to_owned()),
        payload: serde_json::Value::Null,
    })
}

fn main() {
    let stdin = io::stdin();
    let mut line = String::new();
    let read = stdin.lock().read_line(&mut line);
    let Ok(bytes) = read else {
        std::process::exit(fail("failed to read request from stdin"));
    };
    if bytes == 0 || line.trim().is_empty() {
        std::process::exit(fail("empty request"));
    }
    let request: PluginRequest = match serde_json::from_str(line.trim()) {
        Ok(req) => req,
        Err(err) => std::process::exit(fail(&format!("invalid request JSON: {err}"))),
    };
    let code = match request.op.as_str() {
        "echo" | "bounds" => respond(&PluginResponse {
            ok: true,
            error: None,
            payload: request.payload,
        }),
        "pixel" => {
            let arr = request.payload.as_array();
            let channel = |idx: usize| -> u8 {
                arr.and_then(|a| a.get(idx))
                    .and_then(serde_json::Value::as_u64)
                    .map(|v| v.min(255) as u8)
                    .unwrap_or(0)
            };
            let inverted = vec![
                serde_json::json!(255 - channel(0)),
                serde_json::json!(255 - channel(1)),
                serde_json::json!(255 - channel(2)),
                serde_json::json!(channel(3)),
            ];
            respond(&PluginResponse {
                ok: true,
                error: None,
                payload: serde_json::Value::Array(inverted),
            })
        }
        "invert" => {
            let encoded = request
                .payload
                .get("rgba_base64")
                .and_then(serde_json::Value::as_str);
            match encoded.map(base64_decode) {
                Some(Ok(bytes)) => {
                    let inverted: Vec<u8> = bytes
                        .chunks_exact(4)
                        .flat_map(|px| [255 - px[0], 255 - px[1], 255 - px[2], px[3]])
                        .collect();
                    respond(&PluginResponse {
                        ok: true,
                        error: None,
                        payload: serde_json::json!({
                            "rgba_base64": base64_encode(&inverted),
                            "width": request.payload.get("width").cloned().unwrap_or(serde_json::Value::Null),
                            "height": request.payload.get("height").cloned().unwrap_or(serde_json::Value::Null)
                        }),
                    })
                }
                Some(Err(err)) => fail(&format!("invalid RGBA payload: {err}")),
                None => fail("missing rgba_base64 payload"),
            }
        }
        "sleep" => {
            let ms = request
                .payload
                .get("ms")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
                .min(60_000);
            std::thread::sleep(Duration::from_millis(ms));
            respond(&PluginResponse {
                ok: true,
                error: None,
                payload: request.payload,
            })
        }
        "crash" => {
            // Simulates a native plugin segfault/abort; the host must contain it as a crash.
            std::process::exit(17);
        }
        "fail" => fail("sample plugin rejected the request"),
        other => fail(&format!("unknown op '{other}'")),
    };
    std::process::exit(code);
}
