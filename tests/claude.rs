// SPDX-License-Identifier: Apache-2.0
//! The Claude Code side, against a stand-in session in a temporary HOME.

mod common;

use common::{cxc_record, cxc_socket, folder, post, Cxc, FakeClaude, FakeCodex, TempDir};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn start(home: &TempDir) -> Cxc {
    let mut cxc = Cxc::start(&folder(&home.0, "My App"), &[("HOME", &home.0)]);
    cxc.initialize();
    cxc
}

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn list_shows_the_sessions_and_registers_this_one() {
    let home = TempDir::new();
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");
    let _api = FakeClaude::start(&home.0, 2, "api server");
    let mut cxc = start(&home);

    let (text, is_error) = cxc.tool("session_list", json!({}));
    assert!(!is_error, "{text}");
    assert_eq!(
        text,
        "This Codex session is \"codex-my-app\". Other sessions reach it under that name, \
         Claude Code with SendMessage and Codex with session_send.\n\n\
         Claude Code sessions:\n- to: \"api server\" (idle) /work/api server\n- to: \"frontend\" (idle) /work/frontend\n\n\
         Codex sessions: none"
    );

    let pid = cxc.child.id();
    let record = cxc_record(&home.0, pid);
    assert_eq!(record["pid"], pid);
    assert_eq!(record["name"], "codex-my-app");
    assert_eq!(record["entrypoint"], "cxc");
    assert_eq!(record["peerProtocol"], 1);
    assert_eq!(record["status"], "idle");
    // The real path, because `/tmp` is a link on macOS.
    assert_eq!(record["cwd"], home.0.join("My App").canonicalize().unwrap().to_str().unwrap());
    assert!(record["procStart"].is_string());
    assert!(record.get("kind").is_none());
    let socket = cxc_socket(&home.0, pid);
    assert_eq!(socket, home.0.join(format!("socks/cxc-{pid}.sock")));
    assert_eq!(mode(&socket), 0o600);
    assert_eq!(mode(&home.0.join(format!(".claude/sessions/{pid}.json"))), 0o600);
}

#[test]
fn list_without_claude_sessions_registers_nothing() {
    let home = TempDir::new();
    let mut cxc = start(&home);
    let (text, is_error) = cxc.tool("session_list", json!({}));
    assert!(!is_error);
    assert!(text.starts_with("No other Claude Code or Codex session is running"), "{text}");
    let (text, is_error) = cxc.tool("session_send", json!({"to": "frontend", "message": "hi"}));
    assert!(is_error);
    assert!(text.contains("no Claude Code session is running"), "{text}");
    assert!(!home.0.join(".claude/sessions").exists());
}

#[test]
fn send_writes_one_line_in_claude_codes_format() {
    let home = TempDir::new();
    let frontend = FakeClaude::start(&home.0, 1, "frontend");
    let mut cxc = start(&home);

    let (text, is_error) =
        cxc.tool("session_send", json!({"to": "frontend", "message": "Is the API change merged?\nSecond line."}));
    assert!(!is_error, "{text}");
    assert_eq!(text, "Sent to \"frontend\". Claude Code reported no hold or refusal.");

    let line = frontend.line(1);
    let me = format!("uds:{}", cxc_socket(&home.0, cxc.child.id()).display());
    assert_eq!(line["msgV"], 1);
    assert_eq!(line["type"], "user");
    assert_eq!(line["priority"], "next");
    assert_eq!(line["from"], me.as_str());
    assert_eq!(line["msg_id"].as_str().unwrap().len(), 36);
    assert_eq!(line["message"]["role"], "user");
    assert_eq!(
        line["message"]["content"].as_str().unwrap(),
        format!(
            "<cross-session-message from=\"{me}\" from-name=\"codex-my-app\">\n\
             [From a Codex session, not a Claude session and not the user.]\n\
             Is the API change merged?\nSecond line.\n</cross-session-message>"
        )
    );
    // cxc states no permission mode and sends no auth line.
    assert_eq!(frontend.lines().len(), 1);
    assert!(!line.to_string().contains("from-mode"));
}

#[test]
fn send_reports_a_hold_and_a_refusal() {
    let home = TempDir::new();
    let frontend = FakeClaude::start(&home.0, 1, "frontend");
    let mut cxc = start(&home);
    cxc.tool("session_list", json!({}));
    let socket = cxc_socket(&home.0, cxc.child.id());

    let id = cxc.send_tool("session_send", json!({"to": "frontend", "message": "one"}));
    let msg_id = frontend.line(1)["msg_id"].as_str().unwrap().to_string();
    frontend.report(&socket, &msg_id, "held", "The user has to approve it.");
    let (text, is_error) = cxc.tool_result(id);
    assert!(!is_error, "{text}");
    assert_eq!(
        text,
        "Sent to \"frontend\". Claude Code holds the message until the user of that session approves it. \
         Reason given: The user has to approve it."
    );

    let id = cxc.send_tool("session_send", json!({"to": "frontend", "message": "two"}));
    let msg_id = frontend.line(2)["msg_id"].as_str().unwrap().to_string();
    frontend.report(&socket, &msg_id, "refused", "crossSessionInbound is refuse");
    let (text, is_error) = cxc.tool_result(id);
    assert!(is_error, "{text}");
    assert_eq!(
        text,
        "Not delivered to \"frontend\". Claude Code reported \"refused\". Reason given: crossSessionInbound is refuse"
    );
}

#[test]
fn a_late_report_reaches_codex() {
    let home = TempDir::new();
    let frontend = FakeClaude::start(&home.0, 1, "frontend");
    let codex = FakeCodex::new(&home.0);
    let mut cxc = Cxc::start(&folder(&home.0, "My App"), &[("HOME", &home.0), ("CXC_CODEX_BIN", &codex.program)]);
    cxc.initialize();
    cxc.tool("session_send", json!({"to": "frontend", "message": "one"}));
    let msg_id = frontend.line(1)["msg_id"].as_str().unwrap().to_string();
    frontend.report(&cxc_socket(&home.0, cxc.child.id()), &msg_id, "expired", "nobody approved it");
    assert_eq!(
        codex.turn(1),
        "[Notice from cxc, not typed by the user.]\n\
         Claude Code reported \"expired\" (nobody approved it) for a message that this session sent to \"frontend\"."
    );
}

#[test]
fn send_rejects_bad_input() {
    let home = TempDir::new();
    let frontend = FakeClaude::start(&home.0, 1, "frontend");
    let mut cxc = start(&home);
    for (arguments, expected) in [
        (json!({"message": "hi"}), "`to` is required"),
        (json!({"to": "frontend", "message": "  "}), "`message` is required"),
        (json!({"to": "frontend", "message": "x".repeat(100_001)}), "The message has 100001 bytes and the limit is 100000"),
        (json!({"to": "backend", "message": "hi"}), "No live session is named \"backend\". Sessions: \"frontend\"."),
        (json!({"to": "uds:/nowhere/1.sock", "message": "hi"}), "No live session has the address uds:/nowhere/1.sock."),
    ] {
        let (text, is_error) = cxc.tool("session_send", arguments);
        assert!(is_error, "{text}");
        assert!(text.contains(expected), "{text}");
    }
    assert!(frontend.lines().is_empty());
}

#[test]
fn a_shared_name_needs_the_address() {
    let home = TempDir::new();
    let first = FakeClaude::start(&home.0, 1, "dup");
    let second = FakeClaude::start(&home.0, 2, "dup");
    let mut cxc = start(&home);

    let (text, is_error) = cxc.tool("session_send", json!({"to": "dup", "message": "hi"}));
    assert!(is_error);
    assert!(text.contains(&first.address()) && text.contains(&second.address()), "{text}");

    let (text, is_error) = cxc.tool("session_send", json!({"to": second.address(), "message": "hi"}));
    assert!(!is_error, "{text}");
    second.line(1);
    assert!(first.lines().is_empty());
}

#[test]
fn a_name_in_quotes_is_accepted() {
    let home = TempDir::new();
    let frontend = FakeClaude::start(&home.0, 1, "frontend");
    let mut cxc = start(&home);
    let (text, is_error) = cxc.tool("session_send", json!({"to": " \"frontend\" ", "message": "hi"}));
    assert!(!is_error, "{text}");
    assert_eq!(text, "Sent to \"frontend\". Claude Code reported no hold or refusal.");
    frontend.line(1);
}

#[test]
fn only_message_lines_reach_codex() {
    let home = TempDir::new();
    let frontend = FakeClaude::start(&home.0, 1, "frontend");
    let codex = FakeCodex::new(&home.0);
    let mut cxc = Cxc::start(&folder(&home.0, "My App"), &[("HOME", &home.0), ("CXC_CODEX_BIN", &codex.program)]);
    cxc.initialize();
    cxc.tool("session_list", json!({}));
    let socket = cxc_socket(&home.0, cxc.child.id());

    // Claude Code connects and closes without a line when it lists its peers.
    drop(std::os::unix::net::UnixStream::connect(&socket).unwrap());
    post(&socket, "{\"type\":\"auth\",\"token\":\"not used\"}");
    post(&socket, "not json");
    frontend.say(&socket, "frontend", "The build is green.\nShip it?");

    assert_eq!(
        codex.turn(1),
        "[Message from Claude Code session \"frontend\", one of the user's own sessions on this computer. \
         That agent wrote it, the user did not type it.]\n\
         The build is green.\nShip it?\n(To answer, call session_send with to: \"frontend\". The answer goes to that session only, over a local socket.)"
    );
    // The message started a turn, so it is not repeated in a tool result.
    let (text, _) = cxc.tool("session_list", json!({}));
    assert!(!text.contains("---"), "{text}");
    assert_eq!(codex.runs().len(), 1);
}

#[test]
fn the_socket_and_the_registry_file_go_away_at_exit() {
    let home = TempDir::new();
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");

    let mut cxc = start(&home);
    cxc.tool("session_list", json!({}));
    let pid = cxc.child.id();
    let (socket, file) = (cxc_socket(&home.0, pid), home.0.join(format!(".claude/sessions/{pid}.json")));
    assert!(socket.exists() && file.exists());
    assert!(cxc.close());
    assert!(!socket.exists() && !file.exists());

    for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
        let mut cxc = start(&home);
        cxc.tool("session_list", json!({}));
        let pid = cxc.child.id();
        let (socket, file) = (cxc_socket(&home.0, pid), home.0.join(format!(".claude/sessions/{pid}.json")));
        assert!(socket.exists() && file.exists());
        assert_eq!(unsafe { libc::kill(pid as libc::pid_t, signal) }, 0);
        assert!(cxc.child.wait().unwrap().success());
        assert!(!socket.exists() && !file.exists(), "signal {signal}");
    }
}

#[test]
fn files_of_a_dead_cxc_are_removed() {
    let home = TempDir::new();
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let dead = gone.id();
    gone.wait().unwrap();
    let old_socket = home.0.join(format!("socks/cxc-{dead}.sock"));
    let old_file = home.0.join(format!(".claude/sessions/{dead}.json"));
    std::fs::write(&old_socket, "").unwrap();
    // Claude Code removes the registry file of a dead process itself, so a socket can be left alone.
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let lone_socket = home.0.join(format!("socks/cxc-{}.sock", gone.id()));
    gone.wait().unwrap();
    std::fs::write(&lone_socket, "").unwrap();
    // A socket with the name of a dead process stays while something still listens on it.
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let live_socket = home.0.join(format!("socks/cxc-{}.sock", gone.id()));
    gone.wait().unwrap();
    let _listener = std::os::unix::net::UnixListener::bind(&live_socket).unwrap();
    // Files that are not from cxc stay, also when their process is gone.
    let other_socket = home.0.join(format!("socks/{dead}.sock"));
    let other_file = home.0.join(".claude/sessions/7.json");
    std::fs::write(&other_socket, "").unwrap();
    std::fs::write(&other_file, json!({"pid": dead, "kind": "interactive", "messagingSocketPath": other_socket}).to_string())
        .unwrap();
    let record =
        json!({"pid": dead, "name": "codex-my-app", "entrypoint": "cxc", "procStart": "1", "messagingSocketPath": old_socket});
    std::fs::write(&old_file, record.to_string()).unwrap();

    let mut cxc = start(&home);
    let (text, _) = cxc.tool("session_list", json!({}));
    // The name of the dead process is free again.
    assert!(text.starts_with("This Codex session is \"codex-my-app\"."), "{text}");
    assert!(!old_socket.exists() && !old_file.exists() && !lone_socket.exists());
    assert!(other_socket.exists() && other_file.exists() && live_socket.exists());
}

#[test]
fn a_second_session_in_the_same_folder_gets_another_name() {
    let home = TempDir::new();
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");
    let mut first = start(&home);
    let mut second = start(&home);
    let (text, _) = first.tool("session_list", json!({}));
    assert!(text.starts_with("This Codex session is \"codex-my-app\"."), "{text}");
    let (text, _) = second.tool("session_list", json!({}));
    assert!(text.starts_with("This Codex session is \"codex-my-app-2\"."), "{text}");
    // The first Codex session is listed for the second, in a block of its own and without a status.
    let first = home.0.join("My App").canonicalize().unwrap();
    assert!(text.ends_with(&format!("\n\nCodex sessions:\n- to: \"codex-my-app\" {}", first.display())), "{text}");
}

#[test]
fn list_names_the_session_after_its_work() {
    let home = TempDir::new();
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");
    let mut cxc = start(&home);
    let (text, _) = cxc.tool("session_list", json!({"name": "Scheduler flake"}));
    assert!(text.starts_with("This Codex session is \"codex-my-app-scheduler-flake\"."), "{text}");
    let record = cxc_record(&home.0, cxc.child.id());
    assert_eq!(record["name"], "codex-my-app-scheduler-flake");

    // A call without a name keeps the name. A call with other words changes it, and the socket stays.
    let (text, _) = cxc.tool("session_list", json!({}));
    assert!(text.starts_with("This Codex session is \"codex-my-app-scheduler-flake\"."), "{text}");
    let (text, _) = cxc.tool("session_list", json!({"name": "api docs"}));
    assert!(text.starts_with("This Codex session is \"codex-my-app-api-docs\"."), "{text}");
    let renamed = cxc_record(&home.0, cxc.child.id());
    assert_eq!(renamed["name"], "codex-my-app-api-docs");
    assert_eq!(renamed["messagingSocketPath"], record["messagingSocketPath"]);
    assert_eq!(renamed["startedAt"], record["startedAt"]);

    // A second session with the same words gets a number, and keeps it when it passes the words again.
    let mut second = start(&home);
    let (text, _) = second.tool("session_list", json!({"name": "API docs"}));
    assert!(text.starts_with("This Codex session is \"codex-my-app-api-docs-2\"."), "{text}");
    let (text, _) = second.tool("session_list", json!({"name": "API docs"}));
    assert!(text.starts_with("This Codex session is \"codex-my-app-api-docs-2\"."), "{text}");
}

#[test]
fn a_socket_folder_that_others_can_enter_is_refused() {
    let home = TempDir::new();
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");
    std::fs::set_permissions(home.0.join("socks"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut cxc = start(&home);
    let (text, is_error) = cxc.tool("session_list", json!({}));
    assert!(is_error);
    assert!(text.contains("is not a private folder of this user"), "{text}");
}

#[test]
fn a_registry_in_the_working_folder_is_not_read() {
    let home = TempDir::new();
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");
    // No HOME, and the working folder holds a `.claude/sessions` folder with a live session in it.
    let mut cxc = Cxc::start(&home.0, &[]);
    cxc.initialize();
    let (text, is_error) = cxc.tool("session_list", json!({}));
    assert!(!is_error);
    assert!(text.starts_with("No other Claude Code or Codex session is running"), "{text}");
}
