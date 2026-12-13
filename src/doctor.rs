// SPDX-License-Identifier: Apache-2.0
//! `cxc doctor`: checks of what cxc depends on. Each failed check says what to do about it.

use crate::{agents, bridge, claude, codex, MCP_NAME};
use serde_json::Value;
use std::os::unix::net::UnixStream;

struct Report {
    failed: bool,
}

impl Report {
    fn ok(&self, text: &str) {
        crate::say(&format!("ok    {text}"));
    }

    fn note(&self, text: &str) {
        crate::say(&format!("note  {text}"));
    }

    fn fail(&mut self, text: &str) {
        crate::say(&format!("FAIL  {text}"));
        self.failed = true;
    }
}

pub fn run() -> i32 {
    let mut report = Report { failed: false };
    claude_side(&mut report);
    codex_side(&mut report);
    i32::from(report.failed)
}

fn claude_side(report: &mut Report) {
    let Some(registry) = claude::registry_dir() else {
        report.fail("HOME is not set, so cxc cannot find the folder where Claude Code lists its sessions.");
        return;
    };
    if !registry.is_dir() {
        report
            .fail(&format!("{} does not exist. Start Claude Code once. Version 2.1.346 writes this folder.", registry.display()));
        return;
    }
    let live = claude::sessions();
    let sessions: Vec<&claude::Session> = live.iter().filter(|session| session.claude).collect();
    let without_socket = claude::records_without_socket();
    if sessions.is_empty() && without_socket > 0 {
        report.fail(&format!(
            "{without_socket} running Claude Code sessions are listed in {} without a messagingSocketPath, so cxc cannot reach them. \
             Claude Code may have changed the format of these files. cxc was checked with Claude Code 2.1.346.",
            registry.display()
        ));
    } else if sessions.is_empty() && claude::sessions_out_of_sight() {
        report.note(&format!(
            "Claude Code sessions are listed in {}, but their processes cannot be seen from here. A sandbox or a container hides them, \
             which is the case when Codex runs this command itself. Run `cxc doctor` in a terminal, or type `!cxc doctor` in Codex.",
            registry.display()
        ));
    } else if sessions.is_empty() {
        report.note("No Claude Code session is running. cxc needs one to talk to, so start one and run the check again.");
    } else if without_socket > 0 {
        report.note(&format!("{without_socket} running Claude Code sessions have no inbox socket and cannot get messages."));
    }
    let mut blocked = Vec::new();
    for session in &sessions {
        let name = if session.name.is_empty() { "(no name)".to_string() } else { format!("\"{}\"", session.name) };
        // Claude Code makes the same empty connection when it lists its peers.
        match UnixStream::connect(&session.socket) {
            Ok(_) => report.ok(&format!("Claude Code session {name} ({}) in {} accepts messages.", session.status, session.cwd)),
            // The sandbox of macOS leaves the processes visible and refuses the connection with EPERM.
            // A session that is gone gives another error, so a restart is the wrong advice here.
            Err(e) if e.raw_os_error() == Some(libc::EPERM) => blocked.push(name),
            Err(e) => report.fail(&format!(
                "Claude Code session {name} does not accept connections on {}: {e}. Restart that session.",
                session.socket.display()
            )),
        }
    }
    if !blocked.is_empty() {
        report.note(&format!(
            "The system refused a connection to the sockets of these Claude Code sessions with \"Operation not permitted\": {}. \
             A sandbox does that, which is the case when Codex runs this command itself. Run `cxc doctor` in a terminal, \
             or type `!cxc doctor` in Codex.",
            blocked.join(", ")
        ));
    }
    if let Some(dir) = claude::socket_dir(&live) {
        match claude::check_private(&dir) {
            Ok(()) => report.ok(&format!("The socket folder {} is private to this user.", dir.display())),
            Err(e) => report.fail(&format!("cxc will not listen there: {e}. Only this user may have access (mode 0700).")),
        }
    }
    let codex_sessions: Vec<String> = live.iter().filter(|s| s.codex).map(|s| format!("\"{}\"", s.name)).collect();
    if codex_sessions.is_empty() {
        report.note(
            "No Codex session is reachable yet. A session becomes reachable when it first uses session_list or session_send.",
        );
    } else {
        report.ok(&format!("These Codex sessions are reachable: {}.", codex_sessions.join(", ")));
    }
}

fn codex_side(report: &mut Report) {
    match codex::output(&["--version"]) {
        Ok(version) => report.ok(&format!("Found {}.", version.trim())),
        Err(e) => {
            report.fail(&format!("{e}. Install Codex CLI, and check that `codex` is on the PATH."));
            return;
        }
    }
    match codex::output(&["queue", "--help"]) {
        Ok(help) if help.contains("--thread") && help.contains("--message") => {
            report.ok("`codex queue` is there. cxc uses it to start a turn in Codex when Claude sends a message.")
        }
        _ => report.fail("This Codex has no `codex queue --thread --message`. Update Codex CLI. cxc was checked with 0.177.4."),
    }
    let entry =
        codex::output(&["mcp", "get", MCP_NAME, "--json"]).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let Some(entry) = entry else {
        report.fail("cxc is not registered with Codex. Run `cxc setup`.");
        return;
    };
    let command = entry["transport"]["command"].as_str().unwrap_or("");
    if entry["enabled"] == false {
        report.fail("The cxc entry in Codex is disabled. Run `cxc setup` again, which writes an enabled entry.");
    } else if entry["transport"]["args"] != serde_json::json!(["mcp"]) || !std::path::Path::new(command).is_file() {
        report.fail(&format!("Codex starts cxc as `{command}`, and that does not work. Run `cxc setup` again."));
    } else {
        report.ok(&format!("Codex starts `{command} mcp` for its new sessions."));
        let trust = entry["transport"]["env"][bridge::TRUST_ENV] == "1";
        if trust {
            report.note("Codex is told to act on messages from other sessions without asking you first. Run `cxc setup` to turn that off.");
        }
        instruction_file(report, trust);
        let this = std::env::current_exe().and_then(|exe| exe.canonicalize()).ok();
        if this.as_deref() != std::path::Path::new(command).canonicalize().ok().as_deref() {
            report.note("That is another copy of cxc than the one that runs this check. Run `cxc setup` with the copy you want Codex to use.");
        }
    }
}

/// The block of `cxc setup --agents-md`. Without it, GPT-6.3-Astra kept some answers in its own window.
fn instruction_file(report: &mut Report, trust: bool) {
    let Some(path) = agents::path() else { return };
    let file = path.display();
    match agents::found(&path) {
        Err(e) => report.fail(&format!("{e}. Then run `cxc setup --agents-md`.")),
        Ok(agents::Found::Nothing) => report.note(&format!(
            "{file} holds no permission from you for Codex to answer other sessions. Most answers arrive without it. \
             If Codex writes an answer in its own window and does not send it, run `cxc setup --agents-md`."
        )),
        Ok(_) if agents::shadowed(&path) => report.fail(&format!(
            "Codex reads AGENTS.override.md in the same folder in place of {file}, so the lines of cxc in it have no effect. \
             Copy them into that file, or remove that file."
        )),
        Ok(agents::Found::Block { trust: in_block }) if in_block == trust => {
            report.ok(&format!("{file} holds your permission for Codex to answer other sessions."))
        }
        Ok(_) => report.note(&format!(
            "The lines of cxc in {file} do not fit this version of cxc or the entry in Codex. Run `cxc setup` again{}.",
            if trust { " with `--trust-sessions`" } else { "" }
        )),
    }
}
