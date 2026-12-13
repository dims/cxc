// SPDX-License-Identifier: Apache-2.0
//! A minimal MCP server over standard input and output: one JSON-RPC message per line, tools only.
//!
//! It speaks two forms of the protocol. In 2026-07-28 there is no handshake: the client asks
//! `server/discover`, and every request names the version in its `_meta`. Codex 0.177.4 asks for that form
//! first. In the older form the client starts with `initialize`.

use crate::bridge::Bridge;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

const LEGACY_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const MODERN_VERSION: &str = "2026-07-28";
/// Where a request in the 2026-07-28 form names its version.
const VERSION_META_KEY: &str = "io.modelcontextprotocol/protocolVersion";

/// One running tool call, and whether the client cancelled it.
#[derive(Default)]
pub struct Call {
    // (cancelled, finished)
    state: Mutex<(bool, bool)>,
}

impl Call {
    fn cancel(&self) {
        let mut state = self.state.lock().unwrap();
        if !state.1 {
            state.0 = true;
        }
    }

    #[cfg(test)]
    pub fn cancel_for_test(&self) {
        self.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.lock().unwrap().0
    }

    /// Ends the call and says whether it was cancelled. A cancel request that comes later changes nothing,
    /// so the code that asks can rely on the answer: a result is either written or it is not.
    pub fn finish(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        state.1 = true;
        state.0
    }
}

fn write(message: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{message}");
    let _ = out.flush();
}

fn reply(id: &Value, result: Value) {
    write(json!({"jsonrpc": "2.0", "id": id, "result": result}));
}

fn fail(id: &Value, code: i64, message: &str) {
    write(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}));
}

/// In the 2026-07-28 form every result says whether it is complete or asks the client for input.
fn complete(mut result: Value, modern: bool) -> Value {
    if modern {
        result["resultType"] = json!("complete");
    }
    result
}

pub fn serve() -> i32 {
    let bridge = Arc::new(Bridge::new());
    // request id -> running tool call
    let running: Arc<Mutex<HashMap<String, Arc<Call>>>> = Arc::default();

    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            fail(&Value::Null, -32700, "Parse error");
            continue;
        };
        let id = request.get("id").filter(|id| !id.is_null()).cloned();
        let params = &request["params"];
        let version = params["_meta"][VERSION_META_KEY].as_str();
        if let (Some(asked), Some(id)) = (version.filter(|version| *version != MODERN_VERSION), &id) {
            let data = json!({"supported": [MODERN_VERSION], "requested": asked});
            let error = json!({"code": -32022, "message": "Unsupported protocol version", "data": data});
            write(json!({"jsonrpc": "2.0", "id": id, "error": error}));
            continue;
        }
        let modern = version.is_some();
        match (request["method"].as_str().unwrap_or(""), id) {
            ("server/discover", Some(id)) => reply(
                &id,
                json!({
                    "resultType": "complete",
                    "supportedVersions": [MODERN_VERSION],
                    // With the extension Codex names the session of every call, and says when a session ends.
                    "capabilities": {"tools": {}, "extensions": {"codex/connection-lease": {}}},
                    "instructions": Bridge::instructions(),
                    "_meta": {"io.modelcontextprotocol/serverInfo": {"name": "cxc", "version": env!("CARGO_PKG_VERSION")}},
                    // Not to be kept, so that a session started after an update of cxc gets the new text.
                    "ttlMs": 0,
                    "cacheScope": "private",
                }),
            ),
            ("initialize", Some(id)) => {
                let asked = params["protocolVersion"].as_str().unwrap_or("");
                let version = if LEGACY_VERSIONS.contains(&asked) { asked } else { LEGACY_VERSIONS[0] };
                reply(
                    &id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "cxc", "version": env!("CARGO_PKG_VERSION")},
                        "instructions": Bridge::instructions(),
                    }),
                );
            }
            ("ping", Some(id)) => reply(&id, json!({})),
            ("tools/list", Some(id)) => {
                let mut result = json!({"tools": Bridge::tools()});
                if modern {
                    result["ttlMs"] = json!(0);
                    result["cacheScope"] = json!("private");
                }
                reply(&id, complete(result, modern));
            }
            ("tools/call", Some(id)) => {
                let call = Arc::new(Call::default());
                running.lock().unwrap().insert(id.to_string(), call.clone());
                let (bridge, running, params) = (bridge.clone(), running.clone(), params.clone());
                // A call can wait for minutes, so it must not block the reading of a cancel request.
                std::thread::spawn(move || {
                    let name = params["name"].as_str().unwrap_or("");
                    let outcome = bridge.call(name, &params["arguments"], &params["_meta"], &call);
                    running.lock().unwrap().remove(&id.to_string());
                    if call.finish() {
                        return; // a cancelled request gets no response
                    }
                    let (text, is_error) = match outcome {
                        Ok(text) => (text, false),
                        Err(text) => (text, true),
                    };
                    reply(&id, complete(json!({"content": [{"type": "text", "text": text}], "isError": is_error}), modern));
                });
            }
            // Codex says that one of its sessions starts. It names no thread here, so the session
            // still registers with Claude Code at its first tool call.
            ("codex/connection/open", Some(id)) => reply(&id, complete(json!({}), modern)),
            ("codex/connection/release", Some(id)) => {
                if let Some(lease) = params["leaseId"].as_str().filter(|lease| !lease.is_empty()) {
                    bridge.release(lease);
                }
                reply(&id, complete(json!({}), modern));
            }
            ("notifications/cancelled", _) => {
                if let Some(call) = running.lock().unwrap().get(&params["requestId"].to_string()) {
                    call.cancel();
                }
                bridge.wake();
            }
            (method, Some(id)) => fail(&id, -32601, &format!("Method not found: {method}")),
            _ => {} // other notifications need nothing
        }
    }
    bridge.shutdown();
    0
}
