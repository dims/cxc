# Development

cxc is one Rust program with two direct dependencies, `serde_json` and `libc`. It uses the blocking sockets and the threads of the standard library.

## Build and checks

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo +1.80 check --all-targets
```

The last command checks the oldest Rust version that cxc supports, and it needs that toolchain (`rustup toolchain install 1.80`). CI runs the first three commands on Linux and on macOS, and the last command on Linux.

## Tests

The integration tests start the built `cxc` program against a stand-in Claude Code session and a stand-in `codex` program in a temporary folder under `/tmp`. They do not touch `~/.claude`, the socket folder of the machine or the Codex setup of the machine.

| Where | What the tests cover |
|---|---|
| `src/claude.rs` | Addresses, the message line, the delivery report, session names, the file names of a second registration, the choice of the socket folder |
| `src/inbox.rs` | The three ways in which a message reaches Codex, reports, cancelled calls, the order of messages |
| `src/codex.rs` | The thread id, cutting a long text, running a command with a time limit |
| `src/bridge.rs` | The text that Codex reads for a known sender, a shared or missing name, and an unknown sender |
| `src/agents.rs` | The block in `AGENTS.md`: where it goes, a second write, a block without its end, the two forms of the block |
| `tests/claude.rs` | List, send, hold and refusal, bad input, shared names, cleanup at exit and after a kill |
| `tests/codex.rs` | A message that starts a turn, a burst as one turn, failed pushes, `wait_seconds`, the waiver text, Codex to Codex |
| `tests/cli.rs` | `cxc setup` with and without the options, `cxc setup --remove`, `cxc doctor` with each failure, usage and version |
| `tests/mcp.rs` | Both forms of the MCP protocol, a refused version, an unknown tool, bad JSON |
| `tests/shared.rs` | Two sessions of one cxc process, the release of one session, cleanup on a signal and after a kill |

## Checks with live sessions

The tests cannot show what a model does with the texts of cxc. After a change to the instructions, to a tool description, to the first or last line of a message, or to the block of `cxc setup --agents-md`, check the change with Codex sessions.

- **Models.** Check with GPT-6.3-Astra and with GPT-6.1-Sol, because Codex gives the two models different rules about messages to others. `codex -m gpt-6.3-astra` selects the model for one session.
- **A build from the checkout.** `codex -c 'mcp_servers.cxc.command="/path/to/cxc/target/release/cxc"'` runs that build for one session and leaves the config file as it is. With any `-c` option, Codex 0.177.4 runs without its shared background server, and the session has a cxc process of its own.
- **A new session for each trial.** Start each trial as a new Codex session in a new folder, because what you typed earlier in a session changes what Codex does with a later message.
- **Eight sessions or more.** The same texts gave 8 of 8 sent answers in one group of sessions and 7 of 8 in the next.
- **The result.** Take it from the log of the Codex thread, `~/.codex/sessions/<year>/<month>/<day>/rollout-*.jsonl`. A sent answer is a line of the type `event_msg` whose item has the type `McpToolCall` and the tool `session_send`. The lines of the type `turn_context` name the model and the effort. The Codex window is no proof, because it can show an answer that Codex also sent.
- **In a script.** With `tmux send-keys`, send the text and the Enter key in two calls, and wait in between until the text shows in the window. `pgrep -x cxc` counts the cxc processes, and `pgrep -f 'cxc mcp'` also counts the shell that runs it.
- **Leftovers.** After the last `/quit`, wait about a minute, and then look for a cxc process, a socket whose name starts with `cxc-`, and a file in `~/.claude/sessions` with `"entrypoint":"cxc"`.

## Results of the checks

The checks ran on 2026-12-13 with Claude Code 2.1.346, and with Codex CLI 0.177.4 on Linux and 0.177.3 and 0.177.4 on macOS (Apple silicon). Each trial was a new Codex session, and most trials ran at medium effort. Each count is from a small number of sessions with one short question.

The first table shows how many answers GPT-6.3-Astra sent to a question from a Claude Code session. Commit `dd53772` changed the texts of cxc, so that they say whose the other sessions are and where a message goes.

| Texts of cxc | Permission from the user | Answers sent |
|---|---|---|
| Before `dd53772` | None | 6 of 12 on Linux, 1 of 8 on macOS |
| Since `dd53772` | None | 19 of 20 on Linux |
| Any | In the `AGENTS.md` of a folder, or typed in the session | 23 of 23 on Linux, 4 of 4 on macOS |
| Since `dd53772` | The block of `cxc setup --agents-md` in `~/.codex/AGENTS.md` | 6 of 6 on Linux, 2 of 2 on macOS |

GPT-6.1-Sol sent every answer without a permission from the user, on Linux and on macOS.

The second table shows how many Codex sessions registered in their first turn. Most of the sessions started with a short question.

| Model | Lines of `cxc setup --agents-md` | Sessions that registered |
|---|---|---|
| GPT-6.3-Astra | None | 0 of 8 |
| GPT-6.3-Astra | In the `AGENTS.md` of a folder | 15 of 16 |
| GPT-6.3-Astra | In `~/.codex/AGENTS.md` | 5 of 6 on Linux, 2 of 2 on macOS |
| GPT-6.1-Sol | In an `AGENTS.md` | 0 of 2 |

No live check covers the cases below, and the automated tests cover the first, the third and the fourth.

- A Claude Code session that holds or refuses a message, e.g., a session that runs with permission prompts bypassed.
- A version of Claude Code other than 2.1.346 with the second Codex session of a folder.
- The earlier versions of the MCP protocol with a current Codex.
- A cxc process that is killed while it serves two sessions.
- A request for work from one Codex session to another.

## The picture in the README

`docs/images/round-trip.gif` is a recording of a Claude Code session and a Codex session in one folder. It was recorded on 2026-12-14 with Claude Code 2.1.347 (Sonnet 5.5) and Codex CLI 0.177.4 (GPT-6.1-Sol at medium effort). You can make the picture again with the two scripts in `docs/images`.

```
python3 docs/images/record.py /tmp/demo/myapp /tmp/take.json
python3 docs/images/render.py /tmp/take.json docs/images/round-trip.gif --frames /tmp/frames
```

- **`record.py`** starts a tmux server of its own, and it runs `claude` in the upper pane and `codex` in the lower pane, both in the demo folder. It creates the demo folder with one small Python file when the folder does not exist. It types one request into each program, and it saves the text of both panes about ten times a second.
- **`render.py`** draws the saved text as a GIF. It adds a title to each pane and a caption for each step, and it plays the take more than twice as fast as it ran. With `--frames`, it also saves eight frames as PNG files.

`render.py` changes the text in three places, so that the picture shows nothing about the person who recorded it. It replaces the path of the demo folder by `~/src/` and the name of the folder, it removes the name of the machine, and it removes the name of the Claude plan. It stops with an error when a frame still shows the user name, the machine name, the folder above the demo folder, or the name or folder of another session on the machine.

A run needs the items below.

- **Programs.** `tmux`, Python 3 with Pillow, and the DejaVu and Noto fonts in `/usr/share/fonts/truetype`, where Ubuntu puts them.
- **A cxc that works.** `cxc doctor` has to pass.
- **Trust in the demo folder.** Start `claude` and `codex` in the demo folder once by hand and trust the folder in both, because `record.py` does not answer the two questions about trust.
- **A Claude Code that sends without a question.** `record.py` does not answer a permission question either. The recording ran with Claude Code in auto mode, which allowed the message to Codex.

A run takes about a minute. It uses your Claude and Codex accounts, and it leaves one short session in the history of each program. The two models write different text in each run, so look at the frames before you replace the picture.

## Source files

| File | Content |
|---|---|
| `src/main.rs` | The commands `mcp`, `setup` and `doctor`, and the usage text |
| `src/mcp.rs` | The MCP server over standard input and output |
| `src/bridge.rs` | The two tools, the texts that Codex reads, and the wiring between both sides |
| `src/claude.rs` | Everything about Claude Code: registry files, sockets, message lines and session names |
| `src/codex.rs` | Everything about Codex: the thread id and `codex queue` |
| `src/inbox.rs` | Messages from other sessions that Codex has not seen yet |
| `src/doctor.rs` | The checks of `cxc doctor` |
| `src/agents.rs` | The block of `cxc setup --agents-md` in the `AGENTS.md` of Codex |
