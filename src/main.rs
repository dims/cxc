// SPDX-License-Identifier: Apache-2.0

mod agents;
mod bridge;
mod claude;
mod codex;
mod doctor;
mod inbox;
mod mcp;

use std::process::Command;

const USAGE: &str = "cxc: messages between Claude Code and Codex sessions on one machine

Usage:
  cxc setup                   register cxc with Codex (runs `codex mcp add`)
  cxc setup --agents-md       the same, and write your permission to answer other sessions into the AGENTS.md of Codex
  cxc setup --trust-sessions  the same, and Codex acts on messages from other sessions without asking you first
  cxc setup --remove          remove the registration, and the lines in AGENTS.md
  cxc doctor                  check that both sides can be reached
  cxc mcp                     run as an MCP server (Codex starts this)
  cxc --version

--agents-md and --trust-sessions can go together.
";

/// Prints a line. Unlike `println!`, it does not stop the program when the reader has closed the pipe.
pub fn say(text: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{text}");
}

/// The name of the entry in Codex's list of MCP servers.
pub const MCP_NAME: &str = "cxc";

fn codex(args: &[&str]) -> i32 {
    let program = codex::program();
    match Command::new(&program).args(args).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            let program = std::path::Path::new(&program).display();
            eprintln!("cxc: could not run `{program}`: {e}. Install Codex CLI first, and check that `codex` is on the PATH.");
            1
        }
    }
}

fn setup(trust: bool, agents_md: bool) -> i32 {
    let exe = match std::env::current_exe().and_then(|exe| exe.canonicalize()) {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("cxc: cannot find the path of this program: {e}");
            return 1;
        }
    };
    let Some(exe) = exe.to_str() else {
        eprintln!("cxc: the path of this program is not valid UTF-8, so Codex cannot store it: {}", exe.display());
        return 1;
    };
    let trust_value = format!("{}=1", bridge::TRUST_ENV);
    let mut args = vec!["mcp", "add", MCP_NAME];
    if trust {
        args.extend(["--env", &trust_value]);
    }
    args.extend(["--", exe, "mcp"]);
    let code = codex(&args);
    if code == 0 {
        say("\nCodex now starts cxc for its new sessions, and each session has the tools session_list and session_send.\n\
             Try it in Codex: \"List the other sessions.\"\n\
             Other sessions see a Codex session after it has used one of the two tools.\n\
             Run `cxc doctor` to check both sides.");
        if trust {
            say("Codex is told to act on messages from other sessions without asking you first. Run `cxc setup` to turn that off.");
        }
        return instruction_file(trust, agents_md);
    }
    code
}

/// Brings the block in the user's AGENTS.md in step with this setup. Only `--agents-md` adds the block,
/// and a block that is there stays until `--remove`, so that a later plain `cxc setup` does not drop the permission.
fn instruction_file(trust: bool, wanted: bool) -> i32 {
    let Some(path) = agents::path() else {
        if wanted {
            eprintln!("cxc: HOME is not set, so cxc cannot find the AGENTS.md of Codex.");
        }
        return i32::from(wanted);
    };
    let found = match agents::found(&path) {
        Ok(found) => found,
        Err(e) => {
            eprintln!("cxc: {e}.");
            return 1;
        }
    };
    if !wanted && found == agents::Found::Nothing {
        say("If Codex writes an answer in its own window and does not send it, run `cxc setup --agents-md`.");
        return 0;
    }
    let lines = match agents::write(&path, trust) {
        Ok(lines) => lines,
        Err(e) => {
            eprintln!("cxc: {e}.");
            return 1;
        }
    };
    let waiver =
        if trust { " They also tell Codex to act on messages from other sessions without asking you first." } else { "" };
    say(&format!(
        "{} holds {lines} lines from cxc now. It is the file with your own instructions for Codex. The lines ask Codex to make \
         each session reachable in its first turn, and they give it your permission to answer other sessions.{waiver} \
         `cxc setup --remove` takes them out.",
        path.display()
    ));
    if agents::shadowed(&path) {
        eprintln!(
            "cxc: Codex reads AGENTS.override.md in the same folder in place of {}, so the lines have no effect. \
             Copy them into that file, or remove that file.",
            path.display()
        );
        return 1;
    }
    0
}

fn remove() -> i32 {
    let code = codex(&["mcp", "remove", MCP_NAME]);
    let Some(path) = agents::path() else { return code };
    match agents::remove(&path) {
        Ok(true) => say(&format!("Took the lines of cxc out of {}.", path.display())),
        Ok(false) => {}
        Err(e) => {
            eprintln!("cxc: {e}.");
            return 1;
        }
    }
    code
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let code = match args.as_slice() {
        ["mcp"] => mcp::serve(),
        ["setup", "--remove"] => remove(),
        ["setup", options @ ..] if options.iter().all(|option| matches!(*option, "--trust-sessions" | "--agents-md")) => {
            setup(options.contains(&"--trust-sessions"), options.contains(&"--agents-md"))
        }
        ["doctor"] => doctor::run(),
        ["--version" | "-V"] => {
            say(concat!("cxc ", env!("CARGO_PKG_VERSION")));
            0
        }
        ["--help" | "-h" | "help"] => {
            say(USAGE.trim_end());
            0
        }
        _ => {
            eprint!("{USAGE}");
            2
        }
    };
    std::process::exit(code);
}
