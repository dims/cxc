// SPDX-License-Identifier: Apache-2.0
//! The commands a person runs: setup, doctor and the usage text.

mod common;

use common::{FakeClaude, FakeCodex, TempDir};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CXC: &str = env!("CARGO_BIN_EXE_cxc");

fn cxc(home: &Path, codex: &Path, args: &[&str]) -> (i32, String, String) {
    let mut command = Command::new(CXC);
    command.args(args).env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default());
    let Output { status, stdout, stderr } = command.env("HOME", home).env("CXC_CODEX_BIN", codex).output().unwrap();
    (status.code().unwrap(), String::from_utf8(stdout).unwrap(), String::from_utf8(stderr).unwrap())
}

/// A `codex` that answers the questions of `cxc doctor`. `registered` is what `mcp get` prints, if anything.
fn answering_codex(home: &Path, registered: Option<&str>) -> PathBuf {
    let program = home.join("codex-for-doctor");
    let get = match registered {
        Some(json) => format!("echo '{json}'"),
        None => "echo 'Error: No MCP server named cxc found.' >&2; exit 1".to_string(),
    };
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n  --version) echo 'codex-cli 9.9.9';;\n  'queue --help') echo 'Usage: codex queue --thread <THREAD> --message <TEXT>';;\n  \
         'mcp get cxc --json') {get};;\n  *) exit 2;;\nesac\n"
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}

#[test]
fn setup_registers_this_program_with_codex_and_remove_takes_it_out() {
    let home = TempDir::new();
    let codex = FakeCodex::new(&home.0);
    let (code, out, _) = cxc(&home.0, &codex.program, &["setup"]);
    assert_eq!(code, 0);
    assert!(out.contains("session_list and session_send"), "{out}");
    let this = std::fs::canonicalize(CXC).unwrap();
    assert_eq!(codex.run(1), ["mcp", "add", "cxc", "--", this.to_str().unwrap(), "mcp"]);

    let (code, _, _) = cxc(&home.0, &codex.program, &["setup", "--remove"]);
    assert_eq!(code, 0);
    assert_eq!(codex.run(2), ["mcp", "remove", "cxc"]);

    let (code, out, _) = cxc(&home.0, &codex.program, &["setup", "--trust-sessions"]);
    assert_eq!(code, 0);
    assert!(out.contains("without asking you first. Run `cxc setup` to turn that off."), "{out}");
    assert_eq!(codex.run(3), ["mcp", "add", "cxc", "--env", "CXC_TRUST_SESSIONS=1", "--", this.to_str().unwrap(), "mcp"]);
}

#[test]
fn setup_says_what_to_do_when_codex_is_missing_or_fails() {
    let home = TempDir::new();
    let (code, out, err) = cxc(&home.0, Path::new("/nonexistent/codex"), &["setup"]);
    assert_eq!(code, 1);
    assert!(out.is_empty());
    assert!(err.contains("could not run `/nonexistent/codex`") && err.contains("Install Codex CLI first"), "{err}");

    let codex = FakeCodex::failing(&home.0);
    let (code, out, _) = cxc(&home.0, &codex.program, &["setup"]);
    assert_eq!(code, 1);
    assert!(out.is_empty(), "{out}");
}

#[test]
fn doctor_passes_when_both_sides_are_there() {
    let home = TempDir::new();
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");
    let entry = format!(
        "{{\"name\":\"cxc\",\"enabled\":true,\"transport\":{{\"type\":\"stdio\",\"command\":\"{CXC}\",\"args\":[\"mcp\"]}}}}"
    );
    let codex = answering_codex(&home.0, Some(&entry));
    let (code, out, _) = cxc(&home.0, &codex, &["doctor"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(code, 0, "{out}");
    assert_eq!(lines[0], "ok    Claude Code session \"frontend\" (idle) in /work/frontend accepts messages.");
    assert_eq!(lines[1], format!("ok    The socket folder {} is private to this user.", home.0.join("socks").display()));
    assert!(lines[2].starts_with("note  No Codex session is reachable yet."), "{out}");
    assert_eq!(lines[3], "ok    Found codex-cli 9.9.9.");
    assert!(lines[4].starts_with("ok    `codex queue` is there."), "{out}");
    assert_eq!(lines[5], format!("ok    Codex starts `{CXC} mcp` for its new sessions."));
    assert_eq!(lines.len(), 6, "{out}");

    let trusting = entry.replace("\"args\":[\"mcp\"]", "\"args\":[\"mcp\"],\"env\":{\"CXC_TRUST_SESSIONS\":\"1\"}");
    let (code, out, _) = cxc(&home.0, &answering_codex(&home.0, Some(&trusting)), &["doctor"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.ends_with("note  Codex is told to act on messages from other sessions without asking you first. Run `cxc setup` to turn that off.\n"), "{out}");
}

#[test]
fn doctor_fails_with_the_fix_for_each_problem() {
    let home = TempDir::new();
    // No Claude Code folder at all, and cxc is not registered with Codex.
    let codex = answering_codex(&home.0, None);
    let (code, out, _) = cxc(&home.0, &codex, &["doctor"]);
    assert_eq!(code, 1);
    assert!(
        out.contains(&format!("FAIL  {} does not exist. Start Claude Code once.", home.0.join(".claude/sessions").display())),
        "{out}"
    );
    assert!(out.contains("FAIL  cxc is not registered with Codex. Run `cxc setup`."), "{out}");

    // A session whose registry file names no socket, and a socket folder that others can enter.
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");
    std::fs::set_permissions(home.0.join("socks"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let (code, out, _) = cxc(&home.0, &codex, &["doctor"]);
    assert_eq!(code, 1);
    assert!(out.contains("FAIL  cxc will not listen there:") && out.contains("mode 0700"), "{out}");

    // A registration that points at a program that is gone, and no `codex` at all.
    let stale = answering_codex(&home.0, Some("{\"enabled\":true,\"transport\":{\"command\":\"/gone/cxc\",\"args\":[\"mcp\"]}}"));
    let (code, out, _) = cxc(&home.0, &stale, &["doctor"]);
    assert_eq!(code, 1);
    assert!(out.contains("FAIL  Codex starts cxc as `/gone/cxc`, and that does not work. Run `cxc setup` again."), "{out}");
    let (code, out, _) = cxc(&home.0, Path::new("/nonexistent/codex"), &["doctor"]);
    assert_eq!(code, 1);
    assert!(out.contains("FAIL  `/nonexistent/codex --version` could not start:") && out.contains("Install Codex CLI"), "{out}");
}

#[test]
fn doctor_points_at_a_changed_registry_format() {
    let home = TempDir::new();
    let sessions = home.0.join(".claude/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let record = format!("{{\"pid\": {}, \"kind\": \"interactive\", \"inbox\": \"/somewhere/else.sock\"}}", std::process::id());
    std::fs::write(sessions.join("1.json"), record).unwrap();
    let (code, out, _) = cxc(&home.0, &answering_codex(&home.0, None), &["doctor"]);
    assert_eq!(code, 1);
    assert!(out.contains("FAIL  1 running Claude Code sessions are listed in") && out.contains("changed the format"), "{out}");
}

// Only Linux has pid namespaces, and only there cxc compares the pid domain of a registry file with its own.
#[cfg(target_os = "linux")]
#[test]
fn doctor_says_when_it_cannot_see_the_claude_sessions() {
    let home = TempDir::new();
    let sessions = home.0.join(".claude/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    // A session of another pid namespace. A command that Codex runs in its sandbox sees every session like this.
    let record = r#"{"pid": 7, "kind": "interactive", "name": "frontend", "messagingSocketPath": "/s/7.sock", "pidDomain": "linux:0:pid:[1]"}"#;
    std::fs::write(sessions.join("7.json"), record).unwrap();
    let (_, out, _) = cxc(&home.0, &answering_codex(&home.0, None), &["doctor"]);
    assert!(out.contains("note  Claude Code sessions are listed in") && out.contains("type `!cxc doctor` in Codex"), "{out}");
    assert!(!out.contains("No Claude Code session is running"), "{out}");
}

// Only macOS has `sandbox-exec`, the sandbox that Codex puts around the commands it runs itself there. The processes
// of the sessions stay visible in it, and a connection to a Unix socket fails with "Operation not permitted".
#[cfg(target_os = "macos")]
#[test]
fn doctor_says_when_a_sandbox_blocks_the_sockets() {
    let home = TempDir::new();
    let _frontend = FakeClaude::start(&home.0, 1, "frontend");
    let entry = format!(
        "{{\"name\":\"cxc\",\"enabled\":true,\"transport\":{{\"type\":\"stdio\",\"command\":\"{CXC}\",\"args\":[\"mcp\"]}}}}"
    );
    let codex = answering_codex(&home.0, Some(&entry));
    let profile = "(version 1)(allow default)(deny network-outbound (remote unix-socket))";
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command.args(["-p", profile, CXC, "doctor"]).env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default());
    let output = command.env("HOME", &home.0).env("CXC_CODEX_BIN", &codex).output().unwrap();
    let out = String::from_utf8(output.stdout).unwrap();
    let note = "note  The system refused a connection to the sockets of these Claude Code sessions \
                with \"Operation not permitted\": \"frontend\". A sandbox does that";
    assert!(out.starts_with(note) && out.contains("type `!cxc doctor` in Codex"), "{out}");
    assert!(!out.contains("FAIL") && !out.contains("Restart that session"), "{out}");
    assert_eq!(output.status.code(), Some(0), "{out}");
}

#[test]
fn usage_and_version() {
    let home = TempDir::new();
    let nothing = Path::new("/nonexistent/codex");
    let (code, out, err) = cxc(&home.0, nothing, &["bogus"]);
    assert_eq!(code, 2);
    assert!(out.is_empty() && err.starts_with("cxc: messages between Claude Code and Codex sessions"), "{err}");
    let (code, out, _) = cxc(&home.0, nothing, &["--help"]);
    assert_eq!(code, 0);
    assert!(out.contains("cxc setup --remove"), "{out}");
    let (code, out, _) = cxc(&home.0, nothing, &["--version"]);
    assert_eq!((code, out.as_str()), (0, concat!("cxc ", env!("CARGO_PKG_VERSION"), "\n")));
}
