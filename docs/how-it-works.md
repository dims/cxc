# How it works

cxc connects two features that already exist. Each Claude Code session has an inbox that other programs of the same user can write to, and Codex has a command that adds a message to a running session. cxc sits between the two and passes each message on.

## The parts

```mermaid
flowchart LR
    codex["Codex session"]
    cxc(("cxc"))
    claude["Claude Code session"]
    codex -->|"1. calls session_send"| cxc
    cxc -->|"2. writes one line to the inbox socket"| claude
    claude -->|"3. SendMessage writes one line to the socket of cxc"| cxc
    cxc -->|"4. runs codex queue, which starts a turn"| codex
```

A socket here is a Unix socket, which is a file that two programs on the same machine use to send each other data. Only your own user can open the sockets of Claude Code and of cxc.

### What Claude Code provides

- **An inbox for each session.** The inbox is a Unix socket. Anthropic documents the inbox and says that a script may post a message into it.
- **A list of the running sessions.** Claude Code keeps one small JSON file for each running session in `~/.claude/sessions`, and `ListAgents` reads the files. The page calls the folder the registry and the files the registry files.

Anthropic does not document the registry files or the format of a message line. cxc therefore depends on details that an update of Claude Code can change, and `cxc doctor` reports a format that it cannot read.

### What Codex provides

- **It starts and stops cxc.** Codex starts each MCP server itself and stops it when its sessions have ended, so cxc needs no service of its own. Codex talks to cxc over standard input and output.
- **It names the session with each tool call.** A thread is one Codex conversation, and each tool call carries the id of the calling thread.
- **It has a command that starts a turn.** `codex queue --thread <id> --message <text>` adds a message to a running thread, and Codex starts a turn with that text.

## How a Codex session registers

```mermaid
sequenceDiagram
    participant Codex as Codex session
    participant cxc
    participant Files as Socket folder and registry
    participant Claude as Claude Code session
    Codex->>cxc: first tool call, with the thread id
    cxc->>Files: opens its socket
    cxc->>Files: writes a registry file
    cxc-->>Codex: the result of the tool
    Claude->>Files: ListAgents reads the registry files
    Note over Claude: The Codex session is in the list
```

cxc registers a Codex session at the first tool call of the session, because Codex gives cxc the thread id with a tool call and not earlier. `session_list` registers the session only when another Claude Code or Codex session is live, and `session_send` registers the session before it sends.

- **The socket.** cxc opens the socket `cxc-<pid>.sock` in the folder where the Claude Code sessions have their sockets. The folder is `/run/user/<uid>/cc-socks` on the Linux machine of the check, and `/tmp/cc-socks` on the Mac of the check.
- **The registry file.** cxc writes the file `<pid>.json` into `~/.claude/sessions`. Claude Code finds other sessions through the files in that folder, so the Codex session appears in `ListAgents`.
- **The first Codex session.** cxc takes the folder for its socket from a running Claude Code session, or from a Codex session that registered earlier. The first Codex session therefore cannot register on a machine where no Claude Code session runs.
- **The request to register early.** cxc asks Codex in its instruction text to call `session_list` at the start of the first turn. Codex does not always do so.

## A message from Codex to Claude Code

```mermaid
sequenceDiagram
    participant Codex as Codex session
    participant cxc
    participant Claude as Claude Code session
    Codex->>cxc: session_send to "frontend"
    cxc->>Claude: one line to the inbox socket
    Claude-->>cxc: a report of a hold or a refusal
    cxc-->>Codex: "Sent", or what Claude Code reported
    Note over Claude: Claude reads the message
    Claude->>cxc: SendMessage with the answer
    cxc->>Codex: the answer
```

1. Codex calls `session_send` with a session name and a message.
2. cxc reads `~/.claude/sessions` and finds the socket of the live session with that name.
3. cxc writes one JSON line to the socket. The line carries the message, the name of the Codex session, and the address of the socket of cxc as the address for a reply.
4. Claude Code decides whether to deliver the message, as [usage.md](usage.md#when-claude-code-holds-or-refuses-a-message) describes.
5. cxc waits 1.5 seconds for a report of a hold or a refusal, and then tells Codex what happened.
6. Claude reads the message and can answer with `SendMessage` to the address for a reply.

## A message from Claude Code to Codex

```mermaid
sequenceDiagram
    participant Claude as Claude Code session
    participant cxc
    participant Codex as Codex session
    Claude->>cxc: SendMessage writes one line
    alt a session_send call waits for the answer
        cxc-->>Codex: the message is the result of the call
    else no call waits
        cxc->>Codex: codex queue starts a turn with the message
    else codex queue fails
        cxc-->>Codex: the message, with the next tool result
    end
```

1. Claude calls `ListAgents` and sees the Codex session under its name, or Claude answers a message that it received.
2. Claude Code writes one JSON line to the socket of cxc.
3. cxc hands the message to Codex in the first way that applies.
   - A `session_send` call from Codex waits for an answer from that session, so cxc returns the message as the result of the call.
   - Otherwise cxc waits 300 milliseconds for more lines and then runs `codex queue`. The text starts a new turn in the Codex thread, and lines that came close together become one turn.
   - When `codex queue` fails, cxc keeps the message and adds it to the result of the next tool call. The sender is not told about the failure, and the text stays unseen when the Codex session makes no further call to cxc.

## A message from Codex to Codex

A Codex session reaches another Codex session over the same sockets. The cxc of the sender finds the registry file that the cxc of the receiver wrote, and it writes the same kind of line to that socket. The cxc of the receiver hands the message to its Codex thread in the same three ways as a message from Claude.

Only Claude Code sends a report of a hold or a refusal. A send to a Codex session therefore returns at once with "Sent", which means that the line reached the other cxc.

## One cxc process for the sessions of a folder

cxc speaks version 2026-07-28 of the MCP protocol, and also the three versions before it, which start with an `initialize` request.

- **With version 2026-07-28**, which Codex 0.177.4 uses, Codex serves all sessions that run in the same folder with one cxc process. Each tool call carries a lease id, which is a random id that Codex gives a session for its connection to cxc. Codex also tells cxc when it releases a lease, which is the end of the session.
- **With an earlier version**, Codex starts one cxc process for each session.

cxc keeps one registration, one thread id and one store of unseen messages for each session. A further session of the same cxc process gets its own socket, `cxc-<pid>-<n>.sock`, and its own registry file. The name of that file is the process id followed by `<n>` in seven digits, e.g., `41270000001.json`, because Claude Code lists only files whose names are all digits.

## The formats

cxc writes the line below to the inbox socket of a Claude Code session. A line for another Codex session is the same without the first line of the body.

```json
{"msgV":1,"msg_id":"<uuid>","type":"user","priority":"next","from":"uds:/run/user/1000/cc-socks/cxc-4242.sock",
 "message":{"role":"user","content":"<cross-session-message from=\"uds:/run/user/1000/cc-socks/cxc-4242.sock\" from-name=\"codex-myapp\">\n[From a Codex session, not a Claude session and not the user.]\n<body>\n</cross-session-message>"}}
```

The first line of the body states that the sender is Codex, because Claude Code introduces every such message as coming from another Claude session. cxc reads the same kind of line from its own socket, and it ignores an auth line and every field that it does not know.

Claude Code sends back a report like the line below when it holds or refuses a message.

```json
{"type":"control","action":"peer_message_status","status":"held","reason":"...","orig_msg_id":"<uuid>"}
```

cxc writes a registry file like the one below. The file has no `kind` field, because that field marks the sessions of Claude Code itself. cxc recognises its own files by `"entrypoint":"cxc"`.

```json
{"pid":4242,"cwd":"/home/you/src/myapp","name":"codex-myapp-scheduler-flake","nameSource":"user","nameSince":1765500000000,
 "startedAt":1765500000000,"procStart":"4185675","pidDomain":"linux:<machine id>:pid:[4026531836]",
 "peerProtocol":1,"peerFeatures":[],"entrypoint":"cxc","version":"cxc/0.1.0",
 "messagingSocketPath":"/run/user/1000/cc-socks/cxc-4242.sock","status":"idle",
 "updatedAt":1765500000000,"statusUpdatedAt":1765500000000}
```

All code that knows the formats of Claude Code is in `src/claude.rs`.

## The end of a session

- **A session ends.** cxc removes the socket and the registry file of a session when Codex releases the lease of that session. The cxc process ends with its last session.
- **Codex closes the connection, or a signal arrives.** cxc removes the files of all its sessions when Codex closes the connection, and on the signals INT, TERM and HUP.
- **cxc was killed.** A cxc that was killed leaves its sockets and files behind, and the next cxc removes them when it registers a session. Claude Code also removes the registry file of a dead session when it lists the sessions.
- **The cxc process dies while sessions are open.** Codex reports "Transport closed" for both tools in the sessions that the process served, and it does not start cxc again for them. A new Codex session gets a new cxc process.

cxc keeps no state on disk besides the sockets and the registry files, uses no network, and writes no log.

## Limits

- **One machine, one user.** cxc does not connect machines or users.
- **Linux and macOS.** The tests run on both, and cxc was checked with live sessions on both. Windows is not supported.
- **A Codex session is visible after its first tool call.** Codex gives cxc the id of the session with a tool call and not earlier, in every version of the protocol. cxc asks Codex to make the call in its first turn, and Codex does not always do it.
- **The first Codex session needs a Claude Code session.** cxc takes the folder for its socket from a running Claude Code session, or from a Codex session that registered earlier.
- **Codex decides whether it sends an answer.** cxc cannot see that Codex kept one, and the sender gets no report of it. `cxc setup --agents-md` made GPT-6.3-Astra send every answer in the checks, and each count is from a small number of sessions with one kind of question.
- **The size of a message.** A message can hold 100,000 bytes. cxc refuses a longer one from Codex, and it cuts a longer one from Claude with a note in the text.
- **The time to wait.** `wait_seconds` stops at 240, because Codex ends a tool call after 300 seconds by default.
- **`codex exec`.** A `codex exec` run gets an answer only through `wait_seconds`. The run does not see a message that arrives outside of such a call.
- **A closed Codex window.** Codex keeps the session for about a minute after you close its window (59 to 76 seconds in the checks). In that time the session is still listed, and a message still starts a turn in it, which no window shows.
- **A dead cxc process.** The sessions that the process served lose both tools until you start a new Codex session.
- **Details of Claude Code that are not documented.** The registry files and the format of a message line are not documented, so an update of Claude Code can break cxc.
- **The second Codex session of a folder.** For the second and each later Codex session of one cxc process, cxc relies on Claude Code listing a registry file whose name is a number that is no process id. Claude Code 2.1.346 does so. If another version does not, only the first Codex session of each folder is listed there, and the other sessions can still send.
- **The status of a Codex session.** Claude Code shows every Codex session as idle, because cxc does not report whether Codex is busy. A message to a busy Codex session starts its turn after the current one.
- **No report from a Codex session.** A message to a Codex session gets no report of a hold or a refusal, because only Claude Code sends one. `session_send` says "Sent" when the line reached the cxc of the other session.

## Safety

- **Your own user, your own machine.** cxc talks only to sockets and files of your own user on the same machine.
- **A private socket folder.** cxc listens only in a folder that belongs to you and that nobody else can enter (mode 0700), and it creates its socket with mode 0600. It does not send to a socket path that is a symbolic link.
- **No claim of a permission.** cxc does not read the key files of Claude Code sessions, sends no auth line, and states no permission mode. A Claude Code session therefore treats a message from cxc as a message from outside.
- **No change to the settings of Claude Code.** cxc never edits `~/.claude/settings.json`. Whether to set `crossSessionInbound` is your decision.
- **No shell.** The text of a message goes to `codex queue` as one argument, without a shell, so nothing in the text runs as a command. cxc accepts a thread id only in the form of a UUID.
- **Other programs of the same user.** Every process of your user can write to the sockets, which is also true for the sockets of Claude Code. When a message comes from an address that is no known session, cxc tells Codex that the sender is an unknown local program, and the waiver does not cover it.
- **A message is a request.** A message from another agent is a request, and both agents are told so. Review what you let two agents ask of each other, as you would for any tool that can start work.
- **The instruction file of Codex.** cxc writes into the `AGENTS.md` of Codex only when you run `cxc setup --agents-md`, and it changes only its own block there. The block permits an answer to another session and no other work, unless you chose the waiver.
- **The waiver.** `cxc setup --trust-sessions` is off by default, and `cxc doctor` prints a note while it is on. With it, Codex carries out what another session asks for within the limits of its own sandbox and approval settings, so a session that was misled can mislead Codex.
- **No "read" report.** cxc says "sent" and never "read", because Claude Code does not report that Claude read a message.
- **No log.** cxc writes no log and prints no message text.
