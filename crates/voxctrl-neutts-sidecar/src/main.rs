//! VoxCtrl's NeuTTS sidecar.
//!
//! Runs Neuphonic's NeuTTS Mini 1 (<https://github.com/neuphonic/neutts>) in a
//! process of its own, because it brings its own ggml (see Cargo.toml).
//! `voxctrl_tts::neutts` starts it and keeps it alive while the engine is
//! loaded.
//!
//! Protocol: newline-delimited JSON-RPC 2.0 on stdin/stdout, one request at a
//! time. Logs go to stderr.
//!
//! - `ping` → `{ status, engine, version }`; `engine` is false in a build
//!   without NeuTTS (anything but Linux).
//! - `load { backbone, decoder, data_dir, threads }` → `{}`. Writes the word
//!   lists, built-in voices (`voices/<name>.mtv`) and licences this binary
//!   carries into `data_dir`, where NeuTTS reads them.
//! - `speak { text, language, voice: { path, transcript, language } }` →
//!   `{ cut_short }`, preceded by any number of `audio` notifications
//!   `{ pcm_b64 }`: 24 kHz mono 16-bit little-endian samples.
//! - `cancel` (no id, no reply): ends the `speak` in hand early.
//! - `create_voice { encoder, pcm_b64, rate, transcript, language, out }` →
//!   `{ warnings }`: makes the voice file `out` from a recording (`pcm_b64` is
//!   mono `f32` little-endian). `warnings` holds the header's
//!   `NEUTTS_VOICE_WARN_*` bits.

#[cfg_attr(not(neutts), allow(dead_code))]
mod unpack;

#[cfg(neutts)]
mod engine;

use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;
use serde_json::{json, Value};

static CANCELLED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Deserialize)]
struct Request {
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[cfg(not(neutts))]
mod engine {
    use serde_json::Value;

    #[derive(Default)]
    pub struct Engine;

    pub const VERSION: Option<&str> = None;

    impl Engine {
        pub fn call(&mut self, _: &str, _: Value, _: &mut dyn FnMut(Value) -> bool) -> Result<Value, String> {
            Err("this build of VoxCtrl has no NeuTTS".into())
        }
    }
}

fn send(message: Value) -> bool {
    let mut out = io::stdout().lock();
    writeln!(out, "{message}").and_then(|()| out.flush()).is_ok()
}

fn main() {
    let (tx, requests) = std::sync::mpsc::channel::<Result<Request, String>>();
    // Read on a thread of its own, so `cancel` is heard while speaking.
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let request = serde_json::from_str::<Request>(&line).map_err(|e| format!("parse error: {e}"));
            if matches!(&request, Ok(r) if r.method == "cancel") {
                CANCELLED.store(true, Ordering::SeqCst);
            } else if tx.send(request).is_err() {
                return;
            }
        }
        // The app is gone: stop talking to nobody.
        CANCELLED.store(true, Ordering::SeqCst);
    });

    let mut engine = engine::Engine::default();
    for request in requests {
        let (id, result) = match request {
            Err(e) => (Value::Null, Err(e)),
            Ok(r) => {
                let id = r.id.unwrap_or(Value::Null);
                let result = if r.method == "ping" {
                    Ok(json!({ "status": "ok", "engine": cfg!(neutts), "version": engine::VERSION }))
                } else {
                    // A cancel for the request before this one is spent.
                    CANCELLED.store(false, Ordering::SeqCst);
                    engine.call(&r.method, r.params, &mut |params| {
                        send(json!({ "jsonrpc": "2.0", "method": "audio", "params": params }))
                            && !CANCELLED.load(Ordering::SeqCst)
                    })
                };
                (id, result)
            }
        };
        let answered = match result {
            Ok(result) => send(json!({ "jsonrpc": "2.0", "id": id, "result": result })),
            Err(message) => {
                send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": message } }))
            }
        };
        if !answered {
            break;
        }
    }
}
