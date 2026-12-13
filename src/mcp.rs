// SPDX-License-Identifier: Apache-2.0
//! A minimal MCP server over standard input and output: one JSON-RPC message per line, tools only.

use crate::bridge::Bridge;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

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
        match (request["method"].as_str().unwrap_or(""), id) {
            ("initialize", Some(id)) => {
                let asked = params["protocolVersion"].as_str().unwrap_or("");
                let version = if PROTOCOL_VERSIONS.contains(&asked) { asked } else { PROTOCOL_VERSIONS[0] };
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
            ("tools/list", Some(id)) => reply(&id, json!({"tools": Bridge::tools()})),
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
                    reply(&id, json!({"content": [{"type": "text", "text": text}], "isError": is_error}));
                });
            }
            ("notifications/cancelled", _) => {
                if let Some(call) = running.lock().unwrap().get(&params["requestId"].to_string()) {
                    call.cancel();
                }
                bridge.wake();
            }
            // Codex first asks for `server/discover`, and falls back to `initialize` on this error.
            (method, Some(id)) => fail(&id, -32601, &format!("Method not found: {method}")),
            _ => {} // other notifications need nothing
        }
    }
    bridge.shutdown();
    0
}
