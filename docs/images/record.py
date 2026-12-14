#!/usr/bin/env python3
"""Records a Claude Code session and a Codex session in two tmux panes, for the picture of the README.

Usage: record.py DEMO_FOLDER OUT.json

The script starts a tmux server of its own, starts `claude` in the upper pane and `codex` in the lower
pane, types one request into each, and saves what both panes show as text snapshots with their times.
render.py turns the snapshots into a GIF.

Both programs have to trust DEMO_FOLDER already, so start each of them there once by hand first.
A run uses your accounts and leaves one short session in the history of each program.
"""
import glob
import json
import os
import subprocess
import sys
import threading
import time

SOCK = "cxc-recording"
TOP, BOTTOM = "demo:0.0", "demo:0.1"
COLS, TOP_ROWS, BOTTOM_ROWS = 100, 20, 23
SAMPLE = '''import time
import urllib.request


def fetch(url, attempts=3):
    """Fetch a URL and retry when the request fails."""
    for attempt in range(attempts):
        try:
            return urllib.request.urlopen(url, timeout=5).read()
        except Exception:
            time.sleep(2 ** attempt)
    return None
'''

if len(sys.argv) != 3:
    sys.exit(__doc__)
FOLDER, OUT = os.path.realpath(sys.argv[1]), sys.argv[2]


def tmux(*args):
    return subprocess.run(["tmux", "-L", SOCK, *args], capture_output=True, text=True).stdout


def pane(target, colors=True):
    return tmux("capture-pane", "-p", *(["-e"] if colors else []), "-t", target)


def codex_names():
    """The names under which cxc has registered Codex sessions of the demo folder."""
    names = []
    for path in glob.glob(os.path.expanduser("~/.claude/sessions/[0-9]*.json")):
        try:
            record = json.load(open(path))
        except (OSError, ValueError):
            continue
        if record.get("entrypoint") == "cxc" and record.get("cwd") == FOLDER:
            names.append(record.get("name", ""))
    return names


entries = []
stop = threading.Event()
t0 = time.monotonic()


def record():
    last = None
    while not stop.is_set():
        shot = (pane(TOP), pane(BOTTOM))
        if shot != last:
            entries.append({"t": round(time.monotonic() - t0, 3), "top": shot[0], "bottom": shot[1]})
            last = shot
        time.sleep(0.1)


def mark(label):
    entries.append({"t": round(time.monotonic() - t0, 3), "mark": label})
    print(f"{time.monotonic() - t0:6.1f}s  {label}", flush=True)


def type_text(target, text, delay=0.03):
    for ch in text:
        tmux("send-keys", "-t", target, "-l", ch)
        time.sleep(delay)
    # The Enter key goes in a call of its own, after the text shows. Otherwise Codex can lose it.
    time.sleep(0.8)
    tmux("send-keys", "-t", target, "Enter")


def wait_for(target, test, timeout):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if test(pane(target, colors=False)):
            return True
        time.sleep(0.3)
    return False


def wait_stable(target, quiet, timeout):
    """Waits until the pane has not changed for `quiet` seconds."""
    end = time.monotonic() + timeout
    last, since = None, time.monotonic()
    while time.monotonic() < end:
        now = pane(target, colors=False)
        if now != last:
            last, since = now, time.monotonic()
        elif time.monotonic() - since >= quiet:
            return True
        time.sleep(0.3)
    return False


def finish(why=None):
    stop.set()
    if why:
        print("FAILED:", why)
        print("--- upper pane ---\n" + pane(TOP, False) + "\n--- lower pane ---\n" + pane(BOTTOM, False))
    for target, command in ((BOTTOM, "/quit"), (TOP, "/exit")):
        tmux("send-keys", "-t", target, "-l", command)
        time.sleep(1)
        tmux("send-keys", "-t", target, "Enter")
    time.sleep(3)
    tmux("kill-server")
    sys.exit(1 if why else 0)


# The demo folder is a git repository with one small file, and the file has bugs that a review finds.
if not os.path.exists(os.path.join(FOLDER, "retry.py")):
    os.makedirs(FOLDER, exist_ok=True)
    open(os.path.join(FOLDER, "retry.py"), "w").write(SAMPLE)
    git = ["git", "-C", FOLDER, "-c", "user.name=demo", "-c", "user.email=demo@example.com", "-c", "commit.gpgsign=false"]
    for args in (["init", "-q"], ["add", "retry.py"], ["commit", "-q", "-m", "Add fetch with retries"]):
        subprocess.run(git + args, check=True)

# An earlier Codex session of the folder holds the name for about a minute after it ends.
end = time.monotonic() + 150
while codex_names() and time.monotonic() < end:
    time.sleep(2)
if codex_names():
    sys.exit(f"an earlier Codex session of the demo folder is still registered: {codex_names()}")

# A clean environment, so that the two programs do not take themselves for children of another session.
env = {key: os.environ[key] for key in ("HOME", "USER", "LOGNAME", "PATH", "XDG_RUNTIME_DIR") if key in os.environ}
env.update(SHELL="/bin/bash", TERM="xterm-256color", COLORTERM="truecolor", LANG=os.environ.get("LANG", "C.UTF-8"))
shell = "bash --norc --noprofile"
size = ["-x", str(COLS), "-y", str(TOP_ROWS + BOTTOM_ROWS + 1)]
subprocess.run(["tmux", "-L", SOCK, "-f", "/dev/null", "new-session", "-d", "-s", "demo", *size, "-c", FOLDER, shell], env=env, check=True)
tmux("set", "-g", "status", "off")
tmux("set", "-g", "focus-events", "on")
tmux("split-window", "-v", "-t", "demo:0", "-c", FOLDER, shell)
tmux("resize-pane", "-t", TOP, "-y", str(TOP_ROWS))

# Start both programs and wait for their prompts. The recording begins after that.
tmux("send-keys", "-t", BOTTOM, "clear; codex", "Enter")
tmux("send-keys", "-t", TOP, "clear; claude", "Enter")
if not wait_for(BOTTOM, lambda text: "? for shortcuts" in text, 40):
    finish("Codex did not reach its prompt. Start `codex` in the demo folder once by hand and trust the folder.")
if not wait_for(TOP, lambda text: "for shortcuts" in text or "to cycle" in text, 40):
    finish("Claude Code did not reach its prompt. Start `claude` in the demo folder once by hand and trust the folder.")
time.sleep(3)

t0 = time.monotonic()
recorder = threading.Thread(target=record, daemon=True)
recorder.start()
time.sleep(1.5)

mark("type in Codex")
type_text(BOTTOM, 'Register this session for my other sessions under the name "review".')
wait_for(BOTTOM, lambda text: "esc to interrupt" in text, 20)
if not wait_for(BOTTOM, lambda text: "esc to interrupt" not in text and "Worked for" in text, 90):
    finish("Codex did not finish the turn that registers the session")
names = codex_names()
if len(names) != 1:
    finish(f"expected one registered Codex session of the demo folder, found {names}")
mark("registered")
time.sleep(2.0)

mark("type in Claude Code")
type_text(TOP, f"Ask the Codex session {names[0]} to review retry.py. Then tell me its three most important findings, one line each.")
if not wait_for(BOTTOM, lambda text: "[Message from Claude Code session" in text, 90):
    finish("the message did not start a turn in Codex")
mark("turn started in Codex")
wait_for(BOTTOM, lambda text: "esc to interrupt" in text, 30)
if not wait_for(BOTTOM, lambda text: "esc to interrupt" not in text, 240) or not wait_stable(BOTTOM, 2, 30):
    finish("Codex did not finish the review")
mark("Codex finished")
time.sleep(4)
if not wait_stable(TOP, 7, 120):
    finish("Claude Code did not settle")
mark("Claude Code settled")
time.sleep(1)
stop.set()
recorder.join()
json.dump({"folder": FOLDER, "entries": entries}, open(OUT, "w"))
print(f"{len(entries)} entries written to {OUT}")
finish()
