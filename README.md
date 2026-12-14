# cxc

cxc lets Claude Code and Codex work on a task together. One agent can write a change while the other agent reviews it, and either agent can ask the other a question. You do not copy text between the two windows, because cxc carries each message across.

![Claude Code asks Codex for a review, and the answer from Codex shows up in Claude Code.](docs/images/round-trip.gif)

The picture is a recording of a Claude Code session in the upper window and a Codex session in the lower window. It plays more than twice as fast as the two sessions ran, and the path of the folder is shortened. [Development](docs/development.md#the-picture-in-the-readme) describes how the picture is made.

## What you can do with it

- **Get a review from the other agent.** Claude Code writes a change, and Codex reads the change and reports the problems it finds.
- **Ask for a second opinion.** Codex checks its plan with Claude Code before it starts, and it waits for the answer.
- **Split the work.** One session works on the frontend and another session works on the API, and each one tells the other what changed.
- **Hand over a job.** One agent asks the other agent to run the tests and to report the result.

Without cxc, you copy the answer out of one window and paste it into the other window yourself.

## Words on this page

| Word | Meaning |
|---|---|
| Agent | Claude Code or Codex, the program that reads your request and works on your code |
| Session | One running conversation with an agent, in one terminal window |
| Turn | One step of a session, in which the agent works on a request and answers it |
| Tool | An action that an agent can take by itself, e.g., reading a file or sending a message |
| MCP server | A helper program that gives an agent extra tools. Codex starts cxc as an MCP server. |

## How it fits together

```mermaid
flowchart LR
    you(["You"])
    claude["Claude Code session<br/>uses ListAgents and SendMessage"]
    cxc(("cxc"))
    codex["Codex session<br/>uses session_list and session_send"]
    you -->|type a request| claude
    you -->|type a request| codex
    claude <-->|messages| cxc
    cxc <-->|messages| codex
```

- **You run no extra program.** Codex starts cxc when a Codex session needs it and stops it again afterwards.
- **Codex gets two new tools.** `session_list` shows the other sessions, and `session_send` sends one of them a message.
- **Claude Code needs nothing new.** Claude Code already has the tools `ListAgents` and `SendMessage` for its own sessions, and cxc makes each Codex session show up there as one more session.
- **Messages arrive on their own.** A message to a Codex session starts a turn in it, and a message to a Claude Code session shows up in it. Neither agent has to look for new messages.

You never call the tools yourself. You ask in plain words, and the agent picks the tool.

## What you need

- Linux or macOS. Windows is not supported.
- [Claude Code](https://code.claude.com/docs) 2.1.224 or later. Its documentation names 2.1.224 as the first version with messages between sessions.
- [Codex CLI](https://github.com/openai/codex) with the command `codex queue`. Version 0.177.4 has it.
- [Rust](https://rustup.rs) 1.80 or later, which builds cxc.

cxc was checked with Claude Code 2.1.346 and Codex CLI 0.177.4 on Linux, and with Claude Code 2.1.346 and Codex CLI 0.177.3 and 0.177.4 on macOS (Apple silicon). The Codex models in the checks were GPT-6.1-Sol and GPT-6.3-Astra.

## Install

Run the commands below in a terminal.

```
cargo install --locked --git https://github.com/dims/cxc
cxc setup
cxc doctor
```

- **`cargo install`** builds cxc and puts the program into `~/.cargo/bin`. When your shell answers "command not found" for `cxc`, add that folder to your PATH, or type the full path `~/.cargo/bin/cxc`.
- **`cxc setup`** tells Codex to start cxc for its new sessions. You run it once.
- **`cxc doctor`** checks both sides and prints one line for each check.

`cxc doctor` prints lines like the ones below. A line that starts with `ok` passed, a line that starts with `note` gives information, and a line that starts with `FAIL` says what to do.

```
ok    Claude Code session "frontend" (idle) in /home/you/src/myapp accepts messages.
ok    The socket folder /run/user/1000/cc-socks is private to this user.
note  No Codex session is reachable yet. A session becomes reachable when it first uses session_list or session_send.
ok    Found codex-cli 0.177.4.
ok    `codex queue` is there. cxc uses it to start a turn in Codex when Claude sends a message.
ok    Codex starts `/home/you/.cargo/bin/cxc mcp` for its new sessions.
```

You install nothing on the Claude Code side. From a checkout of the repository, use `cargo install --locked --path .` in place of the first command.

## The first conversation between the two agents

1. Open two terminal windows side by side, and go to your project folder in both.
2. Start Claude Code in the first window with `claude`.
3. Start Codex in the second window with `codex`. The Codex session has to be new, because a session that was open before `cxc setup` does not have the tools.
4. Type "List the other sessions." in Codex. Codex shows the Claude Code session with its name, e.g., `frontend`. From now on the Claude Code session can also see the Codex session.
5. Type "Ask the Claude session frontend what it works on, and wait for the answer." in Codex, with the name from step 4. The question shows up in the Claude Code window, and Codex shows the answer when Claude sends it.
6. Type "Which other sessions are running?" in Claude Code. Claude lists the Codex session under a name that starts with `codex-` and the name of your folder, e.g., `codex-myapp-session-listing`.
7. Type "Ask codex-myapp-session-listing how many files are in its folder." in Claude Code, with the name from step 6. A turn starts in the Codex window without a key press, and the answer from Codex arrives in the Claude Code window.

## Things to try

| Where you type | What you type |
|---|---|
| Claude Code | "Ask codex-myapp-api to review my last commit and to report each bug it finds." |
| Claude Code | "Ask codex-myapp-api to run the integration tests and report the result." |
| Codex | "Ask the Claude session frontend whether the retry logic in src/retry.rs looks right, and wait up to 120 seconds for the answer." |
| Codex | "Tell the Claude session frontend that the schema moved to db/schema.sql." |
| Codex | "This session now writes the release notes, tell Claude Code its new name." |

[docs/usage.md](docs/usage.md) describes the two tools, the names of the sessions and what each agent sees.

## Tips for work with two agents

- **Put everything into the message.** The other agent cannot see your conversation, so a message has to name the files and say what you want. Your agent writes the message, and you can ask it to add detail.
- **Ask the agent to wait when you need the answer in the same turn.** Without "wait for the answer", Codex goes on with its work, and the answer arrives later as a new turn.
- **Give each session one job.** A Codex session carries its folder and its job in its name, e.g., `codex-myapp-api`, so the other agent can pick the right session.
- **Look at the other window when no answer comes.** Codex can write an answer in its own window and not send it, and it can stop and ask you a question first. [Setup options](#setup-options) has a remedy for both.
- **Treat a message from an agent as a request.** cxc tells each agent that another agent wrote the message and that you did not type it, so the message is not your approval.

## Setup options

`cxc setup` takes the options `--agents-md` and `--trust-sessions`. You can give either option, both options or no option, and the order of the options does not change the result.

| Command | What Codex is told about a message from another session |
|---|---|
| `cxc setup` | cxc tells Codex to answer the message without asking you. Work that the message asks for counts as a request from a teammate, so Codex can stop and ask you before it does the work. |
| `cxc setup --agents-md` | The same, and your permission to answer is also in `~/.codex/AGENTS.md`, the file that Codex reads as your own instructions. |
| `cxc setup --trust-sessions` | cxc tells Codex to act on the message as on your own request, without asking you first. |
| `cxc setup --agents-md --trust-sessions` | The same as with `--trust-sessions`, and `~/.codex/AGENTS.md` also holds your permission and the waiver. |

- **Start with `cxc setup`.** In the checks, GPT-6.1-Sol sent every answer with the plain setup.
- **Add `--agents-md` when an answer from Codex stays in its own window.** Codex tells its models not to send a message to others without your permission, and GPT-6.3-Astra kept some answers for that reason. A model gives your own instruction file more weight than the text of a tool.
- **Add `--trust-sessions` when Codex should do the work that another session asks for without asking you first.** The sandbox and the approval settings of Codex stay in force. Leave the option off when your sessions read content that you do not trust, because a session that was misled can then pass a request on to Codex.
- **A later run replaces the earlier one.** A `cxc setup` without `--trust-sessions` turns the waiver off again. The lines in `AGENTS.md` stay until you run `cxc setup --remove`.

[docs/setup.md](docs/setup.md) shows what each command writes, and how to update and remove cxc.

## Commands

You run the commands in a terminal. cxc adds no command to Codex or to Claude Code.

| Command | What it does |
|---|---|
| `cxc setup` | Registers cxc with Codex. It takes the options that [Setup options](#setup-options) describes. |
| `cxc setup --remove` | Removes the registration, and the lines that `cxc setup --agents-md` wrote. It takes no other option. |
| `cxc doctor` | Checks both sides and prints one line for each check. |
| `cxc mcp` | Runs the MCP server. Codex starts it, and you do not run it by hand. |
| `cxc --version` | Prints the version. |
| `cxc --help` | Prints the list of commands. |

## When something does not work

Run `cxc doctor` first, because a `FAIL` line names the remedy.

| What you see | What to do |
|---|---|
| Your shell answers "command not found" for `cxc` | Type the full path `~/.cargo/bin/cxc`, or add `~/.cargo/bin` to your PATH. |
| `/mcp` in Codex shows `cxc: unknown` | The session was open before the setup. Start a new Codex session. |
| Claude does not list the Codex session | Type "List the other sessions." in that Codex window. A Codex session registers at its first use of a cxc tool. |
| Codex writes the answer in its own window, and Claude gets nothing | Run `cxc setup --agents-md` and start a new Codex session. |
| Codex asks you before it does what Claude asked for | Answer in the Codex window. To waive the asking for new sessions, run `cxc setup --trust-sessions`. |

[docs/troubleshooting.md](docs/troubleshooting.md) has the full list.

## Safety

- **Everything stays on your computer.** cxc talks only to sockets and files of your own user on the same machine. It uses no network and writes no log.
- **Every message names its sender.** Each agent is told that another agent wrote the message and that you did not type it.
- **cxc claims no permission in Claude Code.** A Claude Code session treats a message from Codex as a message from outside, and a session that runs with permission prompts bypassed holds such a message until you approve it.
- **The waiver is off by default.** With `cxc setup --trust-sessions`, Codex carries out what another session asks for within its own sandbox and approval settings, so a session that was misled by a web page or a file can mislead Codex.

[docs/how-it-works.md](docs/how-it-works.md#safety) has the full list.

## Limits

- cxc works on one machine and for one user, and it does not connect machines.
- Other sessions see a Codex session only after its first use of `session_list` or `session_send`.
- The first Codex session cannot register on a machine where no Claude Code session runs.
- Codex decides whether it sends an answer. cxc cannot see that Codex kept one, and the sender gets no report of it.
- Anthropic documents the inbox of a Claude Code session. It does not document the files that list the sessions or the format of a message, so an update of Claude Code can break cxc, and `cxc doctor` reports a format that it cannot read.

[docs/how-it-works.md](docs/how-it-works.md#limits) has the full list.

## More documentation

| Page | Content |
|---|---|
| [docs/setup.md](docs/setup.md) | What each form of `cxc setup` writes, how the options go together, and how to update and remove cxc |
| [docs/usage.md](docs/usage.md) | The two tools, the names of the sessions, what each agent sees, and work with many sessions |
| [docs/how-it-works.md](docs/how-it-works.md) | The path of a message with diagrams, the files that cxc writes, the limits and the safety rules |
| [docs/troubleshooting.md](docs/troubleshooting.md) | The output of `cxc doctor`, and a list of problems with their remedies |
| [docs/development.md](docs/development.md) | Build, tests, checks with live sessions, how the picture on this page is made, and the source files |

## Development

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo +1.80 check --all-targets
```

[docs/development.md](docs/development.md) describes the tests and the checks with live sessions.

## License

Apache-2.0
