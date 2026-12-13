// SPDX-License-Identifier: Apache-2.0

mod bridge;
mod claude;
mod codex;
mod doctor;
mod inbox;
mod mcp;

use std::process::Command;

const USAGE: &str = "cxc: messages between Claude Code and Codex sessions on one machine

Usage:
  cxc setup                 register cxc with Codex (runs `codex mcp add`)
  cxc setup --trust-claude  the same, and Codex acts on messages from Claude Code without asking you first
  cxc setup --remove        remove that registration
  cxc doctor                check that both sides can be reached
  cxc mcp                   run as an MCP server (Codex starts this)
  cxc --version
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

fn setup(trust: bool) -> i32 {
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
        say("\nCodex now starts cxc with every new session, and the session has the tools claude_list and claude_send.\n\
             Try it in Codex: \"List the Claude Code sessions.\"\n\
             Claude Code sees a Codex session after that session has used one of the two tools.\n\
             Run `cxc doctor` to check both sides.");
        if trust {
            say("Codex is told to act on messages from Claude Code sessions without asking you first. Run `cxc setup` to turn that off.");
        }
    }
    code
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let code = match args[..] {
        ["mcp"] => mcp::serve(),
        ["setup"] => setup(false),
        ["setup", "--trust-claude"] => setup(true),
        ["setup", "--remove"] => codex(&["mcp", "remove", MCP_NAME]),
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
