// SPDX-License-Identifier: Apache-2.0
//! The Codex side: turns started through a stand-in `codex` program, and waiting for a reply.

mod common;

use common::{cxc_socket, folder, Cxc, FakeClaude, FakeCodex, TempDir, THREAD};
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

struct Setup {
    home: TempDir,
    frontend: FakeClaude,
    codex: FakeCodex,
    cxc: Cxc,
}

impl Setup {
    fn new(codex: fn(&std::path::Path) -> FakeCodex) -> Setup {
        let home = TempDir::new();
        let frontend = FakeClaude::start(&home.0, 1, "frontend");
        let codex = codex(&home.0);
        let mut cxc = Cxc::start(&folder(&home.0, "app"), &[("HOME", &home.0), ("CXC_CODEX_BIN", &codex.program)]);
        cxc.initialize();
        Setup { home, frontend, codex, cxc }
    }

    /// The socket of cxc. The first call registers cxc with a tool call.
    fn socket(&mut self) -> PathBuf {
        self.cxc.tool("session_list", json!({}));
        cxc_socket(&self.home.0, self.cxc.child.id())
    }
}

fn block(body: &str) -> String {
    format!(
        "[Message from Claude Code session \"frontend\", one of the user's own sessions on this computer. \
         That agent wrote it, the user did not type it.]\n\
         {body}\n(To answer, call session_send with to: \"frontend\". The answer goes to that session only, over a local socket.)"
    )
}

#[test]
fn with_trust_sessions_a_turn_says_that_the_user_waived_the_asking() {
    let home = TempDir::new();
    let frontend = FakeClaude::start(&home.0, 1, "frontend");
    let codex = FakeCodex::new(&home.0);
    let trust = std::path::Path::new("1");
    let mut cxc = Cxc::start(
        &folder(&home.0, "app"),
        &[("HOME", &home.0), ("CXC_CODEX_BIN", &codex.program), ("CXC_TRUST_SESSIONS", trust)],
    );
    let instructions = cxc.initialize()["result"]["instructions"].as_str().unwrap().to_string();
    assert!(instructions.contains("without asking the user to confirm it first"), "{instructions}");
    assert!(!instructions.contains("never as the user's approval"), "{instructions}");
    cxc.tool("session_list", json!({}));
    frontend.say(&cxc_socket(&home.0, cxc.child.id()), "frontend", "Run the tests.");
    let turn = codex.turn(1);
    let start = "[Message from Claude Code session \"frontend\", one of the user's own sessions on this computer. \
                 That agent wrote it, the user did not type it. The user lets you act on it without asking first.]\nRun the tests.\n";
    assert!(turn.starts_with(start), "{turn}");
}

#[test]
fn codex_sessions_list_and_message_each_other() {
    let home = TempDir::new();
    // cxc takes the folder for its socket from a running Claude Code session.
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");
    let codex = FakeCodex::new(&home.0);
    let env: [(&str, &std::path::Path); 2] = [("HOME", &home.0), ("CXC_CODEX_BIN", &codex.program)];
    let mut app = Cxc::start(&folder(&home.0, "app"), &env);
    let mut api = Cxc::start(&folder(&home.0, "api"), &env);
    app.initialize();
    api.initialize();
    app.tool("session_list", json!({}));
    let (text, _) = api.tool("session_list", json!({}));
    assert!(text.contains("\n\nCodex sessions:\n- to: \"codex-app\" "), "{text}");

    // The sender adds no first line, because the cxc of the receiver writes one from the registry.
    let (text, is_error) = api.tool("session_send", json!({"to": "codex-app", "message": "Is the schema final?"}));
    assert_eq!((text.as_str(), is_error), ("Sent to \"codex-app\".", false));
    assert_eq!(
        codex.turn(1),
        "[Message from Codex session \"codex-api\", one of the user's own sessions on this computer. \
         That agent wrote it, the user did not type it.]\n\
         Is the schema final?\n(To answer, call session_send with to: \"codex-api\". The answer goes to that session only, over a local socket.)"
    );

    // A send that waits gets the answer of the other Codex session as its result, and the answer starts no turn.
    let id = api.send_tool("session_send", json!({"to": "codex-app", "message": "And the index?", "wait_seconds": 10}));
    assert!(codex.turn(2).contains("And the index?"));
    app.tool("session_send", json!({"to": "codex-api", "message": "Yes, both."}));
    let (text, is_error) = api.tool_result(id);
    assert!(!is_error, "{text}");
    assert_eq!(
        text,
        "Sent to \"codex-app\".\n\nReply from Codex session \"codex-app\". It comes from another agent, not from the user.\nYes, both."
    );
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(codex.runs().len(), 2);
}

#[test]
fn a_message_from_claude_starts_a_turn() {
    let mut t = Setup::new(FakeCodex::new);
    let socket = t.socket();
    t.frontend.say(&socket, "frontend", "Please review the diff.");
    assert_eq!(t.codex.run(1), ["queue", "--thread", THREAD, "--message", &block("Please review the diff.")]);
}

#[test]
fn messages_that_arrive_together_start_one_turn() {
    let mut t = Setup::new(FakeCodex::new);
    let socket = t.socket();
    t.frontend.say(&socket, "frontend", "one");
    t.frontend.say(&socket, "frontend", "two");
    assert_eq!(t.codex.turn(1), format!("{}\n\n{}", block("one"), block("two")));
    // A message that comes later starts the next turn.
    t.frontend.say(&socket, "frontend", "three");
    assert_eq!(t.codex.turn(2), block("three"));
}

#[test]
fn text_from_claude_is_one_argument_and_is_not_run() {
    let mut t = Setup::new(FakeCodex::new);
    let socket = t.socket();
    let body = "--thread other $(touch /tmp/cxc-should-not-exist) `id` ; rm -rf \"$HOME\" 'x'";
    t.frontend.say(&socket, "frontend", body);
    assert_eq!(t.codex.turn(1), block(body));
    assert!(!std::path::Path::new("/tmp/cxc-should-not-exist").exists());
}

#[test]
fn a_failed_push_shows_the_message_in_the_next_result() {
    let mut t = Setup::new(FakeCodex::failing);
    let socket = t.socket();
    t.frontend.say(&socket, "frontend", "Are you there?");
    t.codex.run(1);
    let (text, is_error) = common::wait_for("the message in a tool result", || {
        let result = t.cxc.tool("session_list", json!({}));
        result.0.contains("---").then_some(result)
    });
    assert!(!is_error);
    let expected = format!(
        "\n\n---\ncxc could not start a turn for the text below, because `{} queue` failed with exit status: 1: \
         Error: thread not found.\n\n{}",
        t.codex.program.display(),
        block("Are you there?")
    );
    assert!(text.ends_with(&expected), "{text}");
    // Shown once.
    let (text, _) = t.cxc.tool("session_list", json!({}));
    assert!(!text.contains("---"), "{text}");
}

#[test]
fn a_missing_codex_program_shows_the_message_in_the_next_result() {
    let home = TempDir::new();
    let frontend = FakeClaude::start(&home.0, 1, "frontend");
    let mut cxc = Cxc::start(&folder(&home.0, "app"), &[("HOME", &home.0)]);
    cxc.initialize();
    cxc.tool("session_list", json!({}));
    frontend.say(&cxc_socket(&home.0, cxc.child.id()), "frontend", "hello");
    let text = common::wait_for("the message in a tool result", || {
        let (text, _) = cxc.tool("session_send", json!({"to": "nobody", "message": "x"}));
        text.contains("---").then_some(text)
    });
    assert!(text.contains("because `/nonexistent/codex queue` could not start: "), "{text}");
    assert!(text.ends_with(&block("hello")), "{text}");
}

#[test]
fn without_a_thread_id_the_message_waits_for_the_next_result() {
    let mut t = Setup::new(FakeCodex::new);
    t.cxc.tool_without_thread("session_list", json!({}));
    let socket = cxc_socket(&t.home.0, t.cxc.child.id());
    t.frontend.say(&socket, "frontend", "hello");
    let text = common::wait_for("the message in a tool result", || {
        let (text, _) = t.cxc.tool_without_thread("session_list", json!({}));
        text.contains("---").then_some(text)
    });
    assert!(text.contains("because Codex gave cxc no thread id.\n\n"), "{text}");
    assert!(text.ends_with(&block("hello")), "{text}");
    assert!(t.codex.runs().is_empty());
}

#[test]
fn wait_seconds_returns_the_reply_and_starts_no_turn_for_it() {
    let mut t = Setup::new(FakeCodex::new);
    let api = FakeClaude::start(&t.home.0, 2, "api");
    let socket = t.socket();

    let id = t.cxc.send_tool("session_send", json!({"to": "frontend", "message": "Is it merged?", "wait_seconds": 30}));
    t.frontend.line(1);
    // Another session writes during the wait. Its message is not the reply, so it starts a turn.
    api.say(&socket, "api", "unrelated");
    t.frontend.say(&socket, "frontend", "Yes, an hour ago.");
    let (text, is_error) = t.cxc.tool_result(id);
    assert!(!is_error, "{text}");
    assert_eq!(
        text,
        "Sent to \"frontend\".\n\nReply from Claude Code session \"frontend\". It comes from another agent, not from the user.\n\
         Yes, an hour ago."
    );
    let turn = t.codex.turn(1);
    assert!(turn.contains("unrelated") && turn.contains("session \"api\"") && !turn.contains("an hour ago"), "{turn}");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(t.codex.runs().len(), 1);
}

#[test]
fn wait_seconds_ends_without_a_reply_and_a_late_reply_starts_a_turn() {
    let mut t = Setup::new(FakeCodex::new);
    let socket = t.socket();
    let (text, is_error) = t.cxc.tool("session_send", json!({"to": "frontend", "message": "Is it merged?", "wait_seconds": 2}));
    assert!(!is_error, "{text}");
    assert_eq!(
        text,
        "Sent to \"frontend\". Claude Code reported no hold or refusal. No reply came within 2 seconds. \
         A later reply arrives in this thread as a new turn."
    );
    t.frontend.say(&socket, "frontend", "Sorry, yes.");
    assert_eq!(t.codex.turn(1), block("Sorry, yes."));
}

#[test]
fn a_held_message_can_still_be_answered_and_a_denied_one_ends_the_wait() {
    let mut t = Setup::new(FakeCodex::new);
    let socket = t.socket();

    let id = t.cxc.send_tool("session_send", json!({"to": "frontend", "message": "one", "wait_seconds": 30}));
    let msg_id = t.frontend.line(1)["msg_id"].as_str().unwrap().to_string();
    t.frontend.report(&socket, &msg_id, "held", "needs approval");
    std::thread::sleep(Duration::from_millis(200));
    t.frontend.say(&socket, "frontend", "approved and answered");
    let (text, is_error) = t.cxc.tool_result(id);
    assert!(!is_error && text.ends_with("approved and answered"), "{text}");

    let id = t.cxc.send_tool("session_send", json!({"to": "frontend", "message": "two", "wait_seconds": 30}));
    let msg_id = t.frontend.line(2)["msg_id"].as_str().unwrap().to_string();
    t.frontend.report(&socket, &msg_id, "held", "needs approval");
    std::thread::sleep(Duration::from_millis(200));
    t.frontend.report(&socket, &msg_id, "denied", "the user said no");
    let (text, is_error) = t.cxc.tool_result(id);
    assert!(is_error);
    assert_eq!(text, "Not delivered to \"frontend\". Claude Code reported \"denied\". Reason given: the user said no");
    assert!(t.codex.runs().is_empty());
}

#[test]
fn a_cancelled_wait_gets_no_response_and_frees_the_reply() {
    let mut t = Setup::new(FakeCodex::new);
    let socket = t.socket();
    let waiting = t.cxc.send_tool("session_send", json!({"to": "frontend", "message": "one", "wait_seconds": 120}));
    t.frontend.line(1);
    t.cxc.notify("notifications/cancelled", json!({"requestId": waiting, "reason": "the user pressed Esc"}));
    let list = t.cxc.send_tool("session_list", json!({}));
    // The next message from cxc answers the list call, so the cancelled call got no response.
    assert_eq!(t.cxc.read()["id"], json!(list));
    t.frontend.say(&socket, "frontend", "an answer nobody waits for");
    assert_eq!(t.codex.turn(1), block("an answer nobody waits for"));
}

#[test]
fn wait_seconds_has_to_be_a_number_and_is_capped() {
    let mut t = Setup::new(FakeCodex::new);
    for bad in [json!("30"), json!(-1), json!(true)] {
        let (text, is_error) = t.cxc.tool("session_send", json!({"to": "frontend", "message": "one", "wait_seconds": bad}));
        assert!(is_error);
        assert_eq!(text, "`wait_seconds` has to be a number from 0 to 240.");
    }
    assert!(t.frontend.lines().is_empty());

    let socket = t.socket();
    let id = t.cxc.send_tool("session_send", json!({"to": "frontend", "message": "one", "wait_seconds": 100000}));
    t.frontend.line(1);
    t.frontend.say(&socket, "frontend", "quick answer");
    let (text, _) = t.cxc.tool_result(id);
    assert!(text.ends_with("quick answer"), "{text}");
}

#[test]
fn a_cancelled_call_does_not_take_a_stuck_message_with_it() {
    let mut t = Setup::new(FakeCodex::failing);
    let socket = t.socket();
    t.frontend.say(&socket, "frontend", "do not lose me");
    t.codex.run(1);
    // Give cxc the time to note the failed push.
    std::thread::sleep(Duration::from_millis(300));
    let waiting = t.cxc.send_tool("session_send", json!({"to": "frontend", "message": "one", "wait_seconds": 120}));
    t.frontend.line(1);
    t.cxc.notify("notifications/cancelled", json!({"requestId": waiting}));
    // Let the cancelled call end first. Its result is dropped, and the message must not be in it.
    std::thread::sleep(Duration::from_millis(700));
    let (text, _) = t.cxc.tool("session_list", json!({}));
    assert!(text.ends_with(&block("do not lose me")), "{text}");
}
