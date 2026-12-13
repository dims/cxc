// SPDX-License-Identifier: Apache-2.0
//! The MCP handshake and the tool list, against the built binary.

mod common;

use common::{Cxc, TempDir};
use serde_json::{json, Value};

#[test]
fn handshake_and_tool_list() {
    let dir = TempDir::new();
    let mut cxc = Cxc::start(&dir.0, &[("HOME", &dir.0)]);

    // Codex 0.177 asks for this method first and falls back to `initialize` on "method not found".
    let discover = cxc.request("server/discover", json!({}));
    assert_eq!(discover["error"]["code"], -32601);

    let init = cxc.initialize();
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], "cxc");
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("not from the user"), "{instructions}");
    // Answering needs no leave from the user. Work that Claude asks for is still not the user's approval.
    assert!(instructions.contains("answer with session_send without asking the user first"), "{instructions}");
    assert!(instructions.contains("never as the user's approval"), "{instructions}");
    // Codex gives the session id only with a tool call, so cxc asks for one early.
    assert!(
        instructions.contains("At the start of your first turn in a session, call session_list once with a name"),
        "{instructions}"
    );

    assert_eq!(cxc.request("ping", json!({}))["result"], json!({}));

    let tools = cxc.request("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["session_list", "session_send"]);
    assert_eq!(tools["result"]["tools"][0]["annotations"]["readOnlyHint"], true);
    assert_eq!(tools["result"]["tools"][1]["inputSchema"]["required"], json!(["to", "message"]));
}

#[test]
fn older_protocol_version_is_echoed_and_unknown_one_is_replaced() {
    let dir = TempDir::new();
    let mut cxc = Cxc::start(&dir.0, &[("HOME", &dir.0)]);
    let old = cxc.request("initialize", json!({"protocolVersion": "2024-11-05"}));
    assert_eq!(old["result"]["protocolVersion"], "2024-11-05");
    let unknown = cxc.request("initialize", json!({"protocolVersion": "2026-07-28"}));
    assert_eq!(unknown["result"]["protocolVersion"], "2025-06-18");
}

#[test]
fn unknown_tool_is_an_error_result() {
    let dir = TempDir::new();
    let mut cxc = Cxc::start(&dir.0, &[("HOME", &dir.0)]);
    cxc.initialize();
    let (text, is_error) = cxc.tool("no_such_tool", json!({}));
    assert!(is_error);
    assert_eq!(text, "Unknown tool: no_such_tool");
}

#[test]
fn bad_json_gets_a_parse_error_and_the_server_keeps_running() {
    let dir = TempDir::new();
    let mut cxc = Cxc::start(&dir.0, &[("HOME", &dir.0)]);
    cxc.raw("{not json");
    let error = cxc.read();
    assert_eq!(error["error"]["code"], -32700);
    assert_eq!(error["id"], Value::Null);
    assert_eq!(cxc.request("ping", json!({}))["result"], json!({}));
}

#[test]
fn exits_cleanly_when_standard_input_closes() {
    let dir = TempDir::new();
    let mut cxc = Cxc::start(&dir.0, &[("HOME", &dir.0)]);
    cxc.initialize();
    assert!(cxc.close(), "cxc did not exit with status 0 after its input closed");
}
