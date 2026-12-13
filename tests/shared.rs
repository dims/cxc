// SPDX-License-Identifier: Apache-2.0
//! Several Codex sessions served by one cxc process, as Codex 0.177.4 does in the 2026-07-28 form of the
//! protocol for the sessions of one folder.

mod common;

use common::{cxc_records, folder, modern_meta, wait_for, Cxc, FakeClaude, FakeCodex, TempDir, THREAD, THREAD_B};
use serde_json::json;
use std::path::PathBuf;

struct Setup {
    home: TempDir,
    frontend: FakeClaude,
    codex: FakeCodex,
    cxc: Cxc,
}

impl Setup {
    /// One cxc process in the folder `app` that Codex told about the sessions `lease-a` and `lease-b`.
    fn new() -> Setup {
        let home = TempDir::new();
        let frontend = FakeClaude::start(&home.0, 1, "frontend");
        let codex = FakeCodex::new(&home.0);
        let mut cxc = Cxc::start(&folder(&home.0, "app"), &[("HOME", &home.0), ("CXC_CODEX_BIN", &codex.program)]);
        cxc.discover();
        cxc.lease("codex/connection/open", "lease-a");
        cxc.lease("codex/connection/open", "lease-b");
        Setup { home, frontend, codex, cxc }
    }

    /// The registry file names and the sockets of the sessions that the process has registered.
    fn registered(&self) -> Vec<(String, PathBuf)> {
        let records = cxc_records(&self.home.0, self.cxc.child.id());
        records.into_iter().map(|(file, record)| (file, PathBuf::from(record["messagingSocketPath"].as_str().unwrap()))).collect()
    }
}

#[test]
fn two_sessions_of_one_process_register_apart_and_reach_each_other() {
    let mut t = Setup::new();
    let pid = t.cxc.child.id();
    let (text, _) = t.cxc.tool_as("lease-a", THREAD, "session_list", json!({"name": "api"}));
    assert!(text.starts_with("This Codex session is \"codex-app-api\"."), "{text}");
    assert!(text.ends_with("\n\nCodex sessions: none"), "{text}");
    let (text, _) = t.cxc.tool_as("lease-b", THREAD_B, "session_list", json!({"name": "docs"}));
    assert!(text.starts_with("This Codex session is \"codex-app-docs\"."), "{text}");
    // A session lists the other session of its process, and not itself.
    let app = t.home.0.join("app").canonicalize().unwrap();
    assert!(text.ends_with(&format!("\n\nCodex sessions:\n- to: \"codex-app-api\" {}", app.display())), "{text}");

    // Claude Code reads registry files whose names are digits only, and takes the process from the record.
    let registered = t.registered();
    let files: Vec<&str> = registered.iter().map(|(file, _)| file.as_str()).collect();
    assert_eq!(files, [format!("{pid}.json"), format!("{pid}0000001.json")]);
    let (socket_a, socket_b) = (&registered[0].1, &registered[1].1);
    assert_eq!(socket_a.file_name().unwrap().to_str().unwrap(), format!("cxc-{pid}.sock"));
    assert_eq!(socket_b.file_name().unwrap().to_str().unwrap(), format!("cxc-{pid}-1.sock"));

    // A message goes to the thread of the session it was sent to.
    let (text, is_error) =
        t.cxc.tool_as("lease-a", THREAD, "session_send", json!({"to": "codex-app-docs", "message": "Are the docs done?"}));
    assert_eq!((text.as_str(), is_error), ("Sent to \"codex-app-docs\".", false));
    let run = t.codex.run(1);
    assert_eq!(run[..4], ["queue", "--thread", THREAD_B, "--message"]);
    assert!(run[4].starts_with("[Message from Codex session \"codex-app-api\", one of"), "{}", run[4]);
    t.frontend.say(socket_a, "frontend", "Is the API ready?");
    let run = t.codex.run(2);
    assert_eq!(run[..4], ["queue", "--thread", THREAD, "--message"]);
    assert!(run[4].contains("Is the API ready?"), "{}", run[4]);

    // A session cannot send to itself, and a new name does not collide with its own old one.
    let (text, is_error) = t.cxc.tool_as("lease-a", THREAD, "session_send", json!({"to": "codex-app-api", "message": "x"}));
    assert!(is_error && text.starts_with("No live session is named \"codex-app-api\"."), "{text}");
    let (text, _) = t.cxc.tool_as("lease-a", THREAD, "session_list", json!({"name": "api"}));
    assert!(text.starts_with("This Codex session is \"codex-app-api\"."), "{text}");
    let (text, _) = t.cxc.tool_as("lease-a", THREAD, "session_list", json!({"name": "docs"}));
    assert!(text.starts_with("This Codex session is \"codex-app-docs-2\"."), "{text}");
}

#[test]
fn a_session_that_ends_goes_away_and_the_other_stays() {
    let mut t = Setup::new();
    t.cxc.tool_as("lease-a", THREAD, "session_list", json!({}));
    let (text, _) = t.cxc.tool_as("lease-b", THREAD_B, "session_list", json!({}));
    // Both sessions run in one folder, so the second gets a number.
    assert!(text.starts_with("This Codex session is \"codex-app-2\"."), "{text}");
    let registered = t.registered();
    let ((file_a, socket_a), (file_b, socket_b)) = (&registered[0], &registered[1]);
    let sessions = t.home.0.join(".claude/sessions");

    // A send of the first session waits for a reply when Codex ends that session.
    let waiting =
        t.cxc.send_tool_as("lease-a", THREAD, "session_send", json!({"to": "frontend", "message": "x", "wait_seconds": 60}));
    t.frontend.line(1);
    assert_eq!(t.cxc.lease("codex/connection/release", "lease-a")["result"], json!({"resultType": "complete"}));
    let (text, is_error) = t.cxc.tool_result(waiting);
    assert_eq!((text.as_str(), is_error), ("This Codex session has ended.", true));
    assert!(!socket_a.exists() && !sessions.join(file_a).exists());
    assert!(socket_b.exists() && sessions.join(file_b).exists());

    // The other session still gets its messages, and no longer lists the first.
    t.frontend.say(socket_b, "frontend", "Still there?");
    let run = t.codex.run(1);
    assert_eq!(run[..4], ["queue", "--thread", THREAD_B, "--message"]);
    let (text, _) = t.cxc.tool_as("lease-b", THREAD_B, "session_list", json!({}));
    assert!(text.ends_with("\n\nCodex sessions: none"), "{text}");

    assert!(t.cxc.close());
    assert!(!socket_b.exists() && !sessions.join(file_b).exists());
}

#[test]
fn a_call_that_comes_after_the_release_does_not_register_the_session_again() {
    let mut t = Setup::new();
    t.cxc.tool_as("lease-a", THREAD, "session_list", json!({}));
    t.cxc.lease("codex/connection/release", "lease-a");
    let (text, is_error) = t.cxc.tool_as("lease-a", THREAD, "session_list", json!({}));
    assert!(is_error, "{text}");
    assert_eq!(text, "Cannot make this Codex session reachable for other sessions: Codex has ended this session.");
    let (text, is_error) = t.cxc.tool_as("lease-a", THREAD, "session_send", json!({"to": "frontend", "message": "x"}));
    assert_eq!((text.as_str(), is_error), ("Cannot send: Codex has ended this session.", true));
    assert!(t.registered().is_empty());

    // The first call of a session and its release, written one after the other. Whichever cxc handles
    // first, nothing stays registered once both are answered.
    for round in 0..20 {
        let lease = format!("lease-{round}");
        let call = t.cxc.send_tool_as(&lease, THREAD_B, "session_list", json!({}));
        let release = t.cxc.send("codex/connection/release", json!({"_meta": modern_meta(), "leaseId": lease}));
        t.cxc.response(release);
        t.cxc.response(call);
        assert!(t.registered().is_empty(), "round {round}");
    }
}

// Counts the open files of the process through /proc.
#[cfg(target_os = "linux")]
#[test]
fn a_session_that_ends_stops_listening() {
    let mut t = Setup::new();
    t.cxc.tool_as("lease-b", THREAD_B, "session_list", json!({}));
    let open_files = |pid: u32| std::fs::read_dir(format!("/proc/{pid}/fd")).unwrap().count();
    let pid = t.cxc.child.id();
    // The count settles when the threads of the connections that cxc made to its own socket have ended.
    let before = wait_for("a steady count of open files", || {
        let count = open_files(pid);
        std::thread::sleep(std::time::Duration::from_millis(100));
        (open_files(pid) == count).then_some(count)
    });
    for round in 0..5 {
        let lease = format!("lease-{round}");
        let (text, is_error) = t.cxc.tool_as(&lease, THREAD, "session_list", json!({}));
        assert!(!is_error, "{text}");
        t.cxc.lease("codex/connection/release", &lease);
    }
    assert_eq!(t.registered().len(), 1);
    wait_for("the sockets of the ended sessions to close", || (open_files(pid) == before).then_some(()));
}

#[test]
fn a_process_removes_what_an_earlier_process_with_its_id_left() {
    let home = TempDir::new();
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");
    let mut cxc = Cxc::start(&folder(&home.0, "app"), &[("HOME", &home.0)]);
    let pid = cxc.child.id();
    // The second session of a killed process that had the same id: a registry file and a socket without a listener.
    let socket = home.0.join("socks").join(format!("cxc-{pid}-1.sock"));
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    let file = home.0.join(".claude/sessions").join(format!("{pid}0000001.json"));
    let record = json!({"pid": pid, "procStart": "1", "entrypoint": "cxc", "name": "codex-app", "cwd": "/",
        "messagingSocketPath": socket.to_str().unwrap()});
    std::fs::write(&file, record.to_string()).unwrap();

    cxc.initialize();
    let (text, _) = cxc.tool("session_list", json!({}));
    assert!(text.starts_with("This Codex session is \"codex-app\"."), "{text}");
    assert!(!socket.exists() && !file.exists());
    assert_eq!(cxc_records(&home.0, pid).len(), 1);
}

#[test]
fn a_signal_removes_the_files_of_every_session() {
    for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
        let mut t = Setup::new();
        t.cxc.tool_as("lease-a", THREAD, "session_list", json!({}));
        t.cxc.tool_as("lease-b", THREAD_B, "session_list", json!({}));
        let registered = t.registered();
        assert_eq!(registered.len(), 2);
        assert_eq!(unsafe { libc::kill(t.cxc.child.id() as libc::pid_t, signal) }, 0);
        assert!(t.cxc.child.wait().unwrap().success());
        let sessions = t.home.0.join(".claude/sessions");
        for (file, socket) in &registered {
            assert!(!socket.exists() && !sessions.join(file).exists(), "signal {signal}: {file}");
        }
    }
}

#[test]
fn a_later_process_removes_what_a_killed_process_with_two_sessions_left() {
    let mut t = Setup::new();
    t.cxc.tool_as("lease-a", THREAD, "session_list", json!({}));
    t.cxc.tool_as("lease-b", THREAD_B, "session_list", json!({}));
    let registered = t.registered();
    t.cxc.child.kill().unwrap();
    t.cxc.child.wait().unwrap();
    let sessions = t.home.0.join(".claude/sessions");
    assert!(registered.iter().all(|(file, socket)| socket.exists() && sessions.join(file).exists()));

    let mut next = Cxc::start(&folder(&t.home.0, "app"), &[("HOME", &t.home.0)]);
    next.initialize();
    let (text, _) = next.tool("session_list", json!({}));
    // Both names of the killed process are free again.
    assert!(text.starts_with("This Codex session is \"codex-app\"."), "{text}");
    wait_for("the files of the killed process to go away", || {
        registered.iter().all(|(file, socket)| !socket.exists() && !sessions.join(file).exists()).then_some(())
    });
}
