// SPDX-License-Identifier: Apache-2.0

mod bridge;
mod claude;
mod codex;
mod inbox;
mod mcp;

const USAGE: &str = "cxc: messages between Claude Code and Codex sessions on one machine

Usage:
  cxc mcp          run as an MCP server (Codex starts this)
  cxc --version
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("mcp") => mcp::serve(),
        Some("--version" | "-V") => {
            println!("cxc {}", env!("CARGO_PKG_VERSION"));
            0
        }
        _ => {
            eprint!("{USAGE}");
            2
        }
    };
    std::process::exit(code);
}
