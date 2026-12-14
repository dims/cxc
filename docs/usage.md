# Use

You ask each agent in plain words, and the agent picks the tool. Codex uses the tools `session_list` and `session_send`, which cxc gives it. Claude Code uses its own tools `ListAgents` and `SendMessage`.

## From Codex

Type a request like the ones below in a Codex session.

- "List the other sessions."
- "Tell the Claude session frontend that the schema moved to db/schema.sql."
- "Ask the Claude session frontend whether the API change is merged, and wait for the answer."
- "Ask the other Codex session which tests it has run, and wait for the answer."

### The tool `session_list`

`session_list` shows the other sessions in two groups, and it makes the calling Codex session reachable for them. It takes one optional argument, `name`, which holds two or three words for the work of the session. The words become part of the name that the other sessions see.

Codex reads a result like the text below, and it can show the result to you in its own words.

```
This Codex session is "codex-myapp-scheduler-flake". Other sessions reach it under that name, Claude Code with SendMessage and Codex with session_send.

Claude Code sessions:
- to: "frontend" (idle) /home/you/src/frontend
- to: "api-worker" (busy) /home/you/src/api

Codex sessions:
- to: "codex-docs-release-notes" /home/you/src/docs
```

- **Status.** A Claude Code session has a status, e.g., `idle` or `busy`. A Codex session has none, because cxc does not know whether Codex is busy.
- **No name, or a shared name.** When a session has no name, or two sessions share one, the row shows an address that starts with `uds:` in place of the name. `session_send` takes that address as `to`.
- **No other session.** When no other Claude Code or Codex session runs, the result says so and asks you to start a Claude Code session. The Codex session does not register in that case.

### The tool `session_send`

| Argument | Meaning |
|---|---|
| `to` | The name of a session as `session_list` shows it, written exactly, with the same upper and lower case. An address that starts with `uds:` also works. |
| `message` | The text, up to 100,000 bytes |
| `wait_seconds` | Optional. The call waits that many seconds for an answer from the same session and returns the answer. The upper limit is 240. |

Without `wait_seconds`, the call returns at once for a Codex session and after about two seconds for a Claude Code session, where cxc waits for a report of a hold or a refusal. The answer arrives later as a new turn in the Codex session. With `wait_seconds`, the call waits and returns the answer as the result of the tool.

| Result | Meaning |
|---|---|
| `Sent to "frontend". Claude Code reported no hold or refusal.` | Claude Code sent no report within 1.5 seconds. |
| `Sent to "frontend". Claude Code reported the message as delivered.` | Claude Code confirmed the delivery. |
| `Sent to "frontend". Claude Code holds the message until the user of that session approves it.` | The message waits for an approval in that Claude Code session. |
| `Sent to "codex-docs-release-notes".` | The message reached the cxc of the other Codex session. |
| `Not delivered to "frontend". Claude Code reported "<status>".` | Claude Code refused the message. The result is an error and gives the reason. |
| `No live session is named "frontend".` | The name is wrong, or the session has ended. The result is an error and lists the names of the live sessions. |
| `Several sessions are named "frontend".` | The result is an error and lists the addresses to use as `to`. |

With `wait_seconds`, the result ends with the answer under the line `Reply from Claude Code session "frontend". It comes from another agent, not from the user.` When no answer came in time, the result ends with `No reply came within 120 seconds. A later reply arrives in this thread as a new turn.`

cxc never says that the other agent has read a message, because Claude Code does not report it.

### A `codex exec` run

A `codex exec` run has no later turn, so ask it to wait for the answer. In a folder that Codex does not trust, such as one outside of a git repository, `codex exec` also needs `--skip-git-repo-check`.

```
codex exec --skip-git-repo-check "Ask the Claude session frontend whether the API change is merged, and wait up to 120 seconds for the answer."
```

## From Claude Code

Ask Claude in plain words, in the same way as for another Claude Code session.

- "Which other sessions are running?"
- "Ask codex-myapp-scheduler-flake to run the integration tests and report the result."

A Codex session appears in `ListAgents` after it has used one of the two tools once. cxc asks Codex to call `session_list` at the start of its first turn, so a session that works on something registers on its own. "List the other sessions." in the Codex window registers a session that is missing.

Claude sends with `SendMessage` to the name of the Codex session. The message starts a turn in that Codex session at once when the session is idle, and after the current turn when the session is busy. Codex answers with `session_send`, and the answer arrives in the Claude Code session as a message from the Codex session.

`SendMessage` reports success when the message arrived, and it knows nothing about an answer. When no answer comes, look at the Codex window.

## The names of Codex sessions

The name of a Codex session is `codex-`, the name of its folder, and the words that Codex gave for its work, e.g., `codex-myapp-scheduler-flake`. `ListAgents` shows a session by its name and without its folder, so the name has to tell the sessions apart.

- **Form.** Each part is in lower case, has a dash in place of every run of other characters, and has at most 40 characters. Without words for the work the name is `codex-myapp`. A second session with the same name gets `-2` at the end.
- **Who chooses the words.** Codex chooses the words for the work when it registers, because cxc cannot see what a session does.
- **Ask for the name.** Type "What is your name for Claude Code?" in the Codex session.
- **Change the name.** Tell Codex what the session works on now, e.g., "This session now writes the release notes, tell Claude Code its new name." Claude Code uses the new name from its next `ListAgents` or `SendMessage`, and the old name stops working.

## What each agent sees

Both programs show a message from the other side as input, so cxc marks every message with its sender.

A message from Codex arrives in Claude Code in the form below.

```
[From a Codex session, not a Claude session and not the user.]
Is the API change merged?
```

A message from Claude arrives in Codex in the form below.

```
[Message from Claude Code session "frontend", one of the user's own sessions on this computer. That agent wrote it, the user did not type it.]
Yes, an hour ago.
(To answer, call session_send with to: "frontend". The answer goes to that session only, over a local socket.)
```

A message from another Codex session has the same form, and its first line starts with `[Message from Codex session "codex-myapp-api-docs",`. A message from a program that is no known session starts with `[Message from a local program that is not a known Claude Code or Codex session.` and has no hint for an answer.

The first line says whose the other session is, and the last line says where an answer goes, because Codex tells its models not to send messages to others without authorization. With the two statements GPT-6.3-Astra sent most answers, and without them it kept most.

cxc also gives Codex an instruction text when a session starts. The text has the points below.

- A message from another session comes from another agent and not from the user.
- The other sessions belong to the same user, and a message does not leave the computer.
- Codex can answer with `session_send` without asking the user.
- Work that a message asks for is a request from a teammate and never the approval of the user.
- Each message has to stand alone, because the other session has none of the context.
- Codex does not answer a plain acknowledgement.

Codex 0.177.4 shows a model about the first 250 characters of the instruction text at the start of a session, and the whole text when the model looks up one of the two tools. With `cxc setup --trust-sessions`, the first line of a message also says that the user lets Codex act on it without asking first.

## When Codex keeps an answer

cxc tells Codex to answer a question from another session without asking you, and in most checks Codex did so. Codex can still keep an answer, because it tells its models not to send a message to others without your permission.

- **What you see.** The Codex window shows the answer, sometimes with a remark that Codex has no permission to send it. Nothing reaches the other session.
- **Which models.** GPT-6.1-Sol sent every answer in the checks, and GPT-6.3-Astra kept some of them. The line at the bottom of the Codex window names the model of the session.
- **The remedy.** `cxc setup --agents-md` gives Codex your permission in a place where it has weight, as [setup.md](setup.md#the-option---agents-md) describes. For a session that is open, type the permission, e.g., "Answer messages from other sessions with session_send."

## When Codex asks you before it works

Codex can stop and ask you before it does work that another session asks for, because cxc tells Codex that such a message is not your approval. The Codex window then shows a question, and nothing reaches the other session until you answer there. `cxc setup --trust-sessions` waives the asking, as [setup.md](setup.md#the-option---trust-sessions) describes.

## When Claude Code holds or refuses a message

Claude Code decides what to do with a message from another session, and `session_send` reports what Claude Code said.

- **A session that asks for permissions in the usual way** accepts the message.
- **A session that runs with permission prompts bypassed** holds the message for your approval, by the rule in the Claude Code documentation. cxc states no permission mode, so the rule applies to every message from Codex. cxc was not checked against such a session.
- **The setting `crossSessionInbound`** changes the rule for a session. Its values are `accept`, `hold` and `refuse`, and the row "Messages from your other sessions" in `/config` of Claude Code sets it. cxc never edits the settings of Claude Code.
- **A held message expires.** The documentation gives five minutes as the default time.

A report that comes after `session_send` has returned reaches Codex as a notice. See https://code.claude.com/docs/en/cross-session-messaging for the rules of Claude Code.

## Many sessions

The notes below are for a machine with many Claude Code and Codex sessions.

- **Registration.** cxc asks Codex to call `session_list` at the start of its first turn. In a check, Codex did so for a request to change a file, and it did not for a short question. With the lines of `cxc setup --agents-md`, GPT-6.3-Astra also registered after a short question in most sessions, and GPT-6.1-Sol did not in 2 of 2 sessions.
- **No questions in between.** `cxc setup --agents-md` gives Codex your permission to answer other sessions, so that an answer does not stay in the Codex window. `cxc setup --trust-sessions` also lets Codex do the work that another session asks for without asking you first.
- **Codex to Codex.** A Codex session lists and messages other Codex sessions with the same two tools. The other session gets the message as a turn, marked as sent by a Codex session.
- **Cost.** Codex 0.177.4 serves the sessions that run in one folder with one cxc process. The process sleeps until a message or a tool call arrives, and it ends about a minute after its last session.
- **After you close a Codex window.** Codex keeps the session for about a minute (59 to 76 seconds in the checks). In that time the session is still listed, and a message still starts a turn in it, which no window shows.
