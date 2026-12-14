# Troubleshooting

Run `cxc doctor` first. It checks each thing that cxc depends on, and it says what to do for each check that failed.

## The output of `cxc doctor`

`cxc doctor` prints one line for each check. A line starts with `ok`, `note` or `FAIL`. A `note` line gives information and is no failure, and a `FAIL` line says what to do. The exit status is 1 when a check failed and 0 otherwise.

```
ok    Claude Code session "frontend" (idle) in /home/you/src/frontend accepts messages.
ok    The socket folder /run/user/1000/cc-socks is private to this user.
note  No Codex session is reachable yet. A session becomes reachable when it first uses session_list or session_send.
ok    Found codex-cli 0.177.4.
ok    `codex queue` is there. cxc uses it to start a turn in Codex when Claude sends a message.
ok    Codex starts `/home/you/.cargo/bin/cxc mcp` for its new sessions.
ok    /home/you/.codex/AGENTS.md holds your permission for Codex to answer other sessions.
```

| Line | What it checks |
|---|---|
| `Claude Code session ... accepts messages.` | cxc opened a connection to the inbox socket of that session and closed it again. It sent nothing and wrote nothing. |
| `The socket folder ... is private to this user.` | The folder belongs to you, and nobody else can enter it. |
| `No Codex session is reachable yet.` | No Codex session has registered. The line names the reachable Codex sessions when there are some. |
| `Found codex-cli ...` | The `codex` program runs. |
| `` `codex queue` is there. `` | Codex has the command that cxc uses to start a turn. |
| `Codex starts ... for its new sessions.` | The entry of `cxc setup` is there, and the program in it exists. |
| `... holds your permission for Codex to answer other sessions.` | The block of `cxc setup --agents-md` is in the file. The line is a `note` when the file has no block, and the note names that command. |

`cxc doctor` prints one more `note` line while `cxc setup --trust-sessions` is on.

## Inside a Codex session

| What you type in Codex | What happens |
|---|---|
| `/mcp` | Codex shows `cxc: connected (2 tools)`, or `cxc: not started (2 tools)` before the first turn of the session. `/mcp verbose` also shows the names of the two tools. |
| `!cxc doctor` | Codex runs the command as your own shell command, with the same result as in a terminal. |
| `!cxc setup` | The command works as in a terminal, and the session that you typed it in stays as it was. |

Do not ask Codex to run `cxc doctor` or `cxc setup` for you. Codex puts a sandbox around the commands that it runs itself, unless you turned the sandbox off. A sandbox is a set of limits on what a command can read, write and connect to.

- **`cxc doctor` in the sandbox.** On Linux it cannot see the Claude Code sessions, and on macOS it cannot connect to their sockets. It says so in a `note` line.
- **`cxc setup` in the sandbox.** It fails, because the folder of Codex is read-only there.

## Problems and remedies

| What you see | What to do |
|---|---|
| Your shell answers "command not found" for `cxc` | `cargo install` puts cxc into `~/.cargo/bin`. Type the full path `~/.cargo/bin/cxc`, or add that folder to your PATH. Codex is not affected, because the entry of `cxc setup` holds the full path. |
| `/mcp` in Codex shows `cxc: unknown` | The session was open before `cxc setup`. Start a new Codex session. |
| "MCP client for `cxc` failed to start" in a new Codex session | The program that the entry names is gone. Install cxc again, or run `codex mcp remove cxc`. |
| "No other Claude Code or Codex session is running on this computer" | Start a Claude Code session and call `session_list` again. |
| Claude does not list the Codex session | Type "List the other sessions." in that Codex window. The session registers at its first tool call, which Codex makes on its own in most sessions that do work. |
| "No live session is named ..." | Use the name exactly as `session_list` shows it. The error lists the names of the live sessions. |
| "Several sessions are named ..." | Use one of the addresses that the error lists as `to`. |
| Codex writes the answer in its own window, and Claude gets nothing | Run `cxc setup --agents-md` and start a new Codex session. For the open session, type the permission, e.g., "Answer messages from other sessions with session_send." |
| Codex asks you before it does what Claude asked for | Answer in the Codex window. To waive the asking for all new Codex sessions, run `cxc setup --trust-sessions`, and add `--agents-md` when Codex still asks. |
| "Claude Code holds the message until the user of that session approves it" | Approve the message in that Claude Code session, or change `crossSessionInbound` for it. |
| "cxc could not start a turn for the text below, because ..." | Codex could not run `codex queue`. Codex gives an MCP server a small environment, so check that `codex` is on that PATH, or set the full path with `codex mcp add cxc --env CXC_CODEX_BIN=/path/to/codex -- /path/to/cxc mcp`. A later `cxc setup` drops the value, so repeat the long command in its place. |
| "Transport closed" in Codex | The cxc process that served the session is gone. Start a new Codex session. |
| A Codex session shows the old behavior after an update of cxc | A cxc process that is running keeps the old program, and Codex serves the sessions of one folder with one process. Close the Codex sessions of that folder, wait a minute, and start a new one. |
| Claude Code or Codex use another config folder | Pass the folder to cxc with `--env CLAUDE_CONFIG_DIR=...` or `--env CODEX_HOME=...` in the `codex mcp add` command. `cxc setup` and `cxc doctor` read the same two variables from your shell. |
| `cxc doctor` says that the lines of cxc in `AGENTS.md` do not fit | The block is from another version of cxc, or its waiver differs from the entry. Run `cxc setup` again, with `--trust-sessions` when the doctor names that option. |
| `cxc doctor` says that Codex reads `AGENTS.override.md` | Codex reads that file in place of `AGENTS.md`. Copy the block of cxc into that file, or remove that file. |
