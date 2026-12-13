# cxc

cxc lets a Claude Code session and a Codex CLI session on the same machine send each other messages. It is one small Rust program with no service to run. Codex starts it as an MCP server, and Claude Code sees each Codex session as one more session it can message.

- From Codex you get two tools, `claude_list` and `claude_send`.
- From Claude Code you use what is already there, `ListAgents` and `SendMessage`.
- A message from Claude starts a turn in the Codex session, and a message from Codex shows up in the Claude session, so neither side has to poll.

cxc was checked with Claude Code 2.1.346 and Codex CLI 0.177.4 on Linux.

## Install

You need Rust 1.80 or later, Codex CLI, and Claude Code 2.1.224 or later, which its documentation names as the first version with messages between sessions. Cargo installs programs into `~/.cargo/bin`, so that folder has to be on your PATH.

```
cargo install --locked --git https://github.com/dims/cxc
cxc setup
cxc doctor
```

`cxc setup` registers cxc with Codex, and `cxc doctor` checks the result. Both are described under [Commands](#commands). Nothing is installed on the Claude Code side. From a checkout, use `cargo install --locked --path .` in place of the first command.

After the setup, start a new Codex session and ask it to list the Claude Code sessions.

To remove cxc, run `cxc setup --remove` first and `cargo uninstall cxc` second. If the program is already gone, `codex mcp remove cxc` removes the registration.

## Commands

You run these commands in a terminal. cxc adds no command to Codex or to Claude Code.

| Command | What it does |
|---|---|
| `cxc setup` | Registers cxc with Codex, so that Codex starts it with every new session. |
| `cxc setup --trust-claude` | Registers cxc like `cxc setup`, and also lets Codex act on messages from Claude Code without asking you first. |
| `cxc setup --remove` | Removes the registration. |
| `cxc doctor` | Checks both sides and prints one line for each check. |
| `cxc mcp` | Runs the MCP server. Codex starts it, and you do not run it by hand. |
| `cxc --version` | Prints the version. |
| `cxc --help` | Prints the list of commands. |

### cxc setup

Run `cxc setup` once after the install. It runs `codex mcp add cxc -- /full/path/to/cxc mcp` with the path of the program you ran, and Codex writes the entry below into `~/.codex/config.toml`. Codex uses `$CODEX_HOME/config.toml` when `CODEX_HOME` is set.

```toml
[mcp_servers.cxc]
command = "/home/you/.cargo/bin/cxc"
args = ["mcp"]
```

`cxc setup` changes no other file, and no file of Claude Code.

- **New sessions only.** Codex reads the entry when a session starts. A session that was open before the setup does not get the tools, and `/mcp` shows `cxc: unknown` in it. Start a new session. Nothing else has to be restarted.
- **Safe to repeat.** A second `cxc setup` writes the same entry again.
- **Full path.** The entry holds the full path of the program, so run `cxc setup` again after you move cxc. A newer version that `cargo install` puts in the same place needs no new setup.
- **By hand.** You get the same entry when you run the `codex mcp add` command yourself, or when you add the three lines to the file. Write the full path, because `cxc doctor` reports an entry with a bare `cxc` as broken.
- **Extra values.** `cxc setup` writes no `env` values, and `cxc setup --trust-claude` writes one. If you registered cxc with `--env`, as [Troubleshooting](#troubleshooting) describes, a later `cxc setup` drops those values, so repeat the long command in its place, with `--env CXC_TRUST_CLAUDE=1` added when you want that option as well.
- **Check.** `codex mcp get cxc` shows the entry, and `cxc doctor` checks that the program in it exists. Inside a new Codex session, `/mcp` shows `cxc: connected (2 tools)`.
- **Remove.** `cxc setup --remove` runs `codex mcp remove cxc`, and Codex takes the entry out of the file. The cxc of a session that is open keeps running until that session ends.

### cxc setup --trust-claude

A message from Claude reaches Codex marked as sent by another agent. By default cxc tells Codex to answer such a message without asking you, and to treat work that the message asks for as a request from a teammate, which is not your approval. Codex then decides as it would for any request that did not come from you, and it can stop and ask you first.

`cxc setup --trust-claude` waives the asking. It writes the same entry as `cxc setup` with one more value.

```toml
[mcp_servers.cxc.env]
CXC_TRUST_CLAUDE = "1"
```

With that value, cxc tells Codex that you let it act on a message from a Claude Code session as it would on your own request, without asking you to confirm it first.

- **What stays.** The sandbox and the approval settings of Codex stay in force. The option changes what cxc tells Codex and no setting of Codex, so Codex still asks where its own rules say so. Change those rules with `/permissions` in Codex.
- **Who is covered.** The option covers messages from running Claude Code sessions. cxc still marks a message from any other local program as coming from an unknown sender.
- **The risk.** A Claude Code session that was misled, for example by text in a web page or a file, can then pass that on to Codex as a request that Codex carries out. Leave the option off if your Claude Code sessions read content you do not trust.
- **New sessions only.** As with `cxc setup`, the option applies to Codex sessions that start after it.
- **Check and turn off.** `cxc doctor` prints a `note` line while the option is on. `cxc setup` writes the entry without the value and turns the option off.

### cxc doctor

`cxc doctor` prints one line for each check. A line starts with `ok`, `note` or `FAIL`. A `note` line gives information and is no failure, and a `FAIL` line says what to do. The exit status is 1 when a check failed and 0 otherwise.

```
ok    Claude Code session "frontend" (idle) in /home/you/src/frontend accepts messages.
ok    The socket folder /run/user/1000/cc-socks is private to this user.
note  No Codex session is reachable from Claude Code yet. A session becomes reachable when it first uses claude_list or claude_send.
ok    Found codex-cli 0.177.4.
ok    `codex queue` is there. cxc uses it to start a turn in Codex when Claude sends a message.
ok    Codex starts `/home/you/.cargo/bin/cxc mcp` with every new session.
```

To check a Claude Code session, `cxc doctor` opens a connection to the inbox socket of that session and closes it again. It sends nothing and writes nothing.

### Inside a Codex session

| What you type in Codex | What happens |
|---|---|
| A request in plain words, e.g., "List the Claude Code sessions." | Codex calls `claude_list` or `claude_send`. The two tools are the only part of cxc that Codex uses itself. |
| `/mcp` | Codex shows `cxc: connected (2 tools)`. `/mcp verbose` also shows the names of the two tools. |
| `!cxc doctor` | Codex runs the command as your own shell command, with the same result as in a terminal. |
| `!cxc setup` | The command works as in a terminal, and the session you typed it in stays as it was. |

Do not ask Codex to run `cxc doctor` or `cxc setup` for you. Codex puts a sandbox around the commands it runs itself, unless you turned the sandbox off. Inside the sandbox `cxc doctor` cannot see the Claude Code sessions and says so, and `cxc setup` fails because the folder of Codex is read-only there.

## Use from Codex

Ask in plain words, and Codex picks the tool.

- "List the Claude Code sessions."
- "Tell the Claude session frontend that the schema moved to db/schema.sql."
- "Ask the Claude session frontend whether the API change is merged, and wait for the answer."

`claude_list` shows the Claude Code sessions with their names, status and folders. It also makes this Codex session reachable for Claude Code and shows the name it has there. It takes an optional `name`, a few words for the work of the session, which become part of that name.

`claude_send` takes `to`, `message` and an optional `wait_seconds`.

- `to` is the name of a Claude Code session as `claude_list` shows it, written exactly, with the same upper and lower case. Claude Code gives each session its name. When a session has no name, or two sessions share one, `claude_list` shows an address that starts with `uds:` in place of the name, and `to` takes that address.
- Without `wait_seconds` the call returns after about two seconds, and the answer from Claude arrives later as a new turn in the Codex session.
- With `wait_seconds` (up to 240) the call waits and returns the answer as the tool result.

A `codex exec` run has no later turn, so ask it to wait for the answer. In a folder that Codex does not trust, such as one outside of a git repository, `codex exec` also needs `--skip-git-repo-check`.

```
codex exec --skip-git-repo-check "Ask the Claude session frontend whether the API change is merged, and wait up to 120 seconds for the answer."
```

## Use from Claude Code

A Codex session appears in `ListAgents` after it has used one of the two tools once. cxc asks Codex to call `claude_list` at the start of its first turn, so a session that works on something registers on its own. Ask Claude in plain words.

- "Which other sessions are running?"
- "Ask codex-myapp to run the integration tests and report the result."

The name of a Codex session is `codex-`, the name of its folder, and the words that Codex gave for its work, e.g., `codex-myapp-scheduler-flake`. Each part is in lower case, has a dash in place of every run of other characters, and has at most 40 characters. Without words for the work the name is `codex-myapp`. A second session with the same name gets `-2` at the end. `claude_list` shows the name to the Codex session, and [Many sessions](#many-sessions) says how to change it.

Claude sends with `SendMessage` to the name of the Codex session. The message starts a turn in that Codex session at once when it is idle, and after the current turn when it is busy. Codex answers with `claude_send`, and the answer arrives in the Claude session as a message from `codex-myapp`.

Codex answers a question from Claude without asking you. Before Codex does work that Claude asks for, it can stop and ask you, because cxc tells Codex that a message from Claude is not your approval. The Codex window then shows a question, and nothing reaches Claude until you answer there. `SendMessage` reports success in both cases, because it reports that the message arrived and knows nothing about an answer. `cxc setup --trust-claude` waives the asking, as [Commands](#cxc-setup---trust-claude) describes.

## Many sessions

The notes below are for a machine with many Claude Code and Codex sessions.

- **Names.** `ListAgents` shows a session by its name and without its folder, so the name of a Codex session holds the folder and the work. Codex chooses the words for the work when it registers, and cxc asks it to register again with new words when the work changes.
- **Registration.** cxc asks Codex to call `claude_list` at the start of its first turn. In a check, Codex did so for a request to change a file, and it did not for a short question. A session that has not registered is missing from `ListAgents`, and "List the Claude Code sessions" in that Codex window registers it.
- **The name of a window.** Ask the Codex session "What is your name for Claude Code?". To change the name, tell Codex what the session works on now, e.g., "This session now writes the release notes, tell Claude Code its new name." Claude Code uses the new name from its next `ListAgents` or `SendMessage`, and the old name stops working.
- **No questions in between.** Codex answers Claude without asking you. `cxc setup --trust-claude` also lets Codex do the work that Claude asks for without asking you first.
- **Claude Code sessions that bypass permission prompts.** By the rule in the Claude Code documentation, such a session holds every message from Codex for your approval, as [the section below](#when-claude-code-holds-or-refuses-a-message) explains. cxc was not checked against such a session. To accept the messages, set "Messages from your other sessions" in `/config` of Claude Code, which stores `crossSessionInbound`.
- **Cost.** Each Codex session has its own cxc process, which sleeps until a message or a tool call arrives.
- **Codex to Codex.** cxc does not connect two Codex sessions. A Claude Code session can pass a message on.

## What each side sees

Both programs show a message from the other side as input, so cxc marks every message with its sender.

A message from Codex arrives in Claude Code in this form.

```
[From a Codex session, not a Claude session and not the user.]
Is the API change merged?
```

A message from Claude arrives in Codex in this form.

```
[Message from Claude Code session "frontend". It was sent by another agent, not typed by the user.]
Yes, an hour ago.
(To answer, call claude_send with to: "frontend". An answer needs no approval from the user.)
```

cxc also tells Codex, in the instructions of the MCP server, that such a message comes from another agent, that Codex can answer it without asking the user, and that work the message asks for is a teammate's request and never the user's approval. With `cxc setup --trust-claude` the first line of the message also says that the user lets Codex act on it without asking first.

## How it works

- Codex starts `cxc mcp` for each session and talks to it over standard input and output.
- At the first tool call, cxc opens the Unix socket `cxc-<pid>.sock` in the folder where the Claude Code sessions have their sockets, and writes the file `<pid>.json` into `~/.claude/sessions`. On the Linux machine of the check, the socket folder is `/run/user/<uid>/cc-socks`. Claude Code finds other sessions through the files in `~/.claude/sessions`, so the Codex session appears in `ListAgents`.
- For a message from Codex, cxc writes one line to the inbox socket of the Claude session.
- For a message from Claude, Claude Code writes one line to the socket of cxc. If a `claude_send` call is waiting for an answer from that session, the call returns it. Otherwise cxc runs `codex queue --thread <id> --message <text>`, the Codex command that adds a message to a session that exists, and Codex starts a turn with that text. If `codex queue` fails, the text goes out with the result of the next tool call. Claude is not told about the failure, and the text stays unseen when the Codex session makes no further call to cxc.
- When the Codex session ends, cxc removes its socket and its file. A cxc that was killed leaves both behind, and the next cxc removes them. Claude Code also removes the file of a dead session when it lists the sessions. After you have removed cxc for good, you can delete a leftover `cxc-<pid>.sock` by hand.

cxc keeps no state on disk besides the socket and the file, uses no network, and writes no log.

## When Claude Code holds or refuses a message

Claude Code decides what to do with a message from another session. A session that asks for permissions in the usual way accepts it. The Claude Code documentation says that a session holds a message for its user's approval when the sender runs in another permission mode. cxc states no permission mode, so expect a session that runs with permission prompts bypassed to hold messages from Codex. The setting `crossSessionInbound` in the Claude Code settings changes the rule for a session. Its values are `accept`, `hold` and `refuse`, and the row "Messages from your other sessions" in `/config` sets it. The documentation gives five minutes as the time after which a held message expires by default. See https://code.claude.com/docs/en/cross-session-messaging for the details. cxc never edits Claude Code settings.

`claude_send` reports what Claude Code said. The result is "reported no hold or refusal" when nothing came back within 1.5 seconds, "holds the message" for a hold, and an error for a refusal. A report that comes later reaches Codex as a notice. cxc never says that Claude has read a message, because Claude Code does not report it.

## Limits

- cxc works on one machine and for one user. It does not connect machines.
- A Codex session is visible to Claude Code only after its first use of `claude_list` or `claude_send`, and only if a Claude Code session was running at that moment. Codex gives cxc the id of the session with a tool call and not earlier, so cxc cannot register a session before that call. cxc asks Codex to make the call in its first turn, and Codex does not always do it.
- A message can hold 100,000 bytes. cxc refuses a longer one from Codex, and cuts a longer one from Claude with a note in the text.
- `wait_seconds` stops at 240, because Codex ends a tool call after 300 seconds by default.
- A `codex exec` run gets an answer only through `wait_seconds`. A message from Claude that arrives outside of such a call is not seen by the run.
- After you close a Codex window, Codex keeps the session for about a minute (76 seconds in a test). In that time the session is still listed, and a message from Claude still starts a turn in it, which no window shows.
- If the cxc process of a session dies, Codex reports "Transport closed" for both tools and does not start cxc again. Start a new Codex session.
- Anthropic documents the inbox socket of a session. The files in `~/.claude/sessions` and the format of a message line are not documented, so an update of Claude Code can break cxc. `cxc doctor` reports a format it cannot read.
- The tests run on Linux and macOS. Nobody has used cxc with real sessions on macOS yet. Windows is not supported.
- Claude Code shows every Codex session as idle, because cxc does not report whether Codex is busy. A message to a busy Codex session starts its turn after the current one.
- cxc connects Claude Code with Codex only. It does not connect two Codex sessions.

## Safety

- cxc does not read the key files of Claude Code sessions, sends no auth line, and states no permission mode. A Claude Code session treats its messages as messages from outside.
- cxc listens only in a folder that belongs to the user and that nobody else can enter, and its socket is created with mode 0600. It does not send to a socket path that is a symbolic link.
- The text of a message goes to `codex queue` as one argument, without a shell.
- Every process of the same user can write to these sockets, which is also true for the sockets of Claude Code. When a message comes from an address that is not a running Claude Code session, cxc tells Codex that the sender is an unknown local program.
- A message from another agent is a request, and both agents are told so. Review what you let two agents ask of each other, as you would for any tool that can start work.
- `cxc setup --trust-claude` is off by default. With it, Codex carries out what a Claude Code session asks for within the limits of its own sandbox and approval settings, so a Claude Code session that was misled can mislead Codex.

## Troubleshooting

Run `cxc doctor` first.

| What you see | What to do |
|---|---|
| "No Claude Code sessions are running on this computer" | Start a Claude Code session and call `claude_list` again. |
| Claude does not list the Codex session | Ask Codex to list the Claude Code sessions once. The session registers at its first tool call, which Codex makes on its own in most sessions that do work. |
| "Claude Code holds the message until the user of that session approves it" | Approve it in that Claude Code session, or change `crossSessionInbound` for it. |
| "cxc could not start a turn for the text below, because ..." | Codex could not run `codex queue`. Codex gives an MCP server a small environment, so check that `codex` is on that PATH, or set the full path with `codex mcp add cxc --env CXC_CODEX_BIN=/path/to/codex -- /path/to/cxc mcp`. A later `cxc setup` drops the value, so repeat this command in its place. |
| "Transport closed" in Codex | The cxc process of that session is gone. Start a new Codex session. |
| Claude Code or Codex use another config folder | Pass it to cxc in the same way, with `--env CLAUDE_CONFIG_DIR=...` or `--env CODEX_HOME=...`. `cxc setup` and `cxc doctor` read the same two variables from your shell. |
| "MCP client for `cxc` failed to start" in a new Codex session | The program that the entry names is gone. Install cxc again, or run `codex mcp remove cxc`. |
| Codex asks you before it does what Claude asked for | Answer in the Codex window. To waive the asking for all new Codex sessions, run `cxc setup --trust-claude`. |

## Development

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo +1.80 check --all-targets
```

The last command checks the oldest Rust version that cxc supports, and it needs that toolchain (`rustup toolchain install 1.80`). The tests start the real `cxc` program against a stand-in Claude Code session and a stand-in `codex` program in a temporary folder under `/tmp`. They do not touch `~/.claude` or the Codex setup of the machine.

The code is in seven files.

| File | Content |
|---|---|
| `src/main.rs` | The commands `mcp`, `setup` and `doctor` |
| `src/mcp.rs` | The MCP server over standard input and output |
| `src/bridge.rs` | The two tools and the wiring between both sides |
| `src/claude.rs` | Everything about Claude Code: registry files, sockets and message lines |
| `src/codex.rs` | Everything about Codex: the thread id and `codex queue` |
| `src/inbox.rs` | Messages from Claude that Codex has not seen yet |
| `src/doctor.rs` | The checks of `cxc doctor` |

## License

Apache-2.0
