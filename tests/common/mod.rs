// SPDX-License-Identifier: Apache-2.0
//! Test helpers: a `cxc mcp` child process driven over its standard input and output.
#![allow(dead_code)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// A made-up thread id. No test may reach a real Codex thread.
pub const THREAD: &str = "0199a7c4-3f2e-7b61-9d05-6c1e8f4a2b70";
/// A second made-up thread id, for a second Codex session in one cxc process.
pub const THREAD_B: &str = "0199a7c4-3f2e-7b61-9d05-6c1e8f4a2b71";

/// What Codex 0.177.4 puts into the `_meta` of every request in the 2026-07-28 form of the protocol.
pub fn modern_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "codex-mcp-client", "title": "Codex", "version": "0.177.4"},
        "io.modelcontextprotocol/clientCapabilities": {"extensions": {"codex/connection-lease": {}}},
    })
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A fresh folder with a short path, because a Unix socket path is limited to about 100 bytes.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> TempDir {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = PathBuf::from(format!("/tmp/cxc-t{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct Cxc {
    pub child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    /// Responses that were read while a test waited for another one.
    early: Vec<Value>,
}

impl Cxc {
    /// Starts `cxc mcp` with only the given environment, the way Codex starts it with a small one.
    pub fn start(cwd: &Path, env: &[(&str, &Path)]) -> Cxc {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cxc"));
        command.arg("mcp").current_dir(cwd).env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default());
        // Without this a test would run the `codex` of the machine. A test that needs one passes a `FakeCodex`.
        command.env("CXC_CODEX_BIN", "/nonexistent/codex");
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Cxc { child, stdin, stdout, next_id: 0, early: Vec::new() }
    }

    /// Writes one raw line, for input that is not valid JSON.
    pub fn raw(&mut self, line: &str) {
        writeln!(self.stdin.as_mut().unwrap(), "{line}").unwrap();
    }

    /// Reads the next message of any kind.
    pub fn read(&mut self) -> Value {
        let mut line = String::new();
        assert!(self.stdout.read_line(&mut line).unwrap() > 0, "cxc closed its output");
        serde_json::from_str(&line).unwrap()
    }

    pub fn notify(&mut self, method: &str, params: Value) {
        let line = json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string();
        writeln!(self.stdin.as_mut().unwrap(), "{line}").unwrap();
    }

    /// Sends a request without waiting for its response, and returns its id.
    pub fn send(&mut self, method: &str, params: Value) -> u64 {
        self.next_id += 1;
        let line = json!({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params}).to_string();
        writeln!(self.stdin.as_mut().unwrap(), "{line}").unwrap();
        self.next_id
    }

    /// Reads responses until the one with this id arrives. Two responses can come in either order,
    /// so the others are kept for a later call.
    pub fn response(&mut self, id: u64) -> Value {
        if let Some(found) = self.early.iter().position(|message| message["id"] == json!(id)) {
            return self.early.remove(found);
        }
        loop {
            let mut line = String::new();
            assert!(self.stdout.read_line(&mut line).unwrap() > 0, "cxc closed its output before answering request {id}");
            let message: Value = serde_json::from_str(&line).unwrap();
            if message["id"] == json!(id) {
                return message;
            }
            self.early.push(message);
        }
    }

    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        self.response(id)
    }

    pub fn initialize(&mut self) -> Value {
        let result = self.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}),
        );
        self.notify("notifications/initialized", Value::Null);
        result
    }

    /// Asks for the description of the server, which is the first request of Codex 0.177.4.
    pub fn discover(&mut self) -> Value {
        self.request("server/discover", json!({"_meta": modern_meta()}))
    }

    /// Tells cxc that a Codex session starts or ends, with `codex/connection/open` or `codex/connection/release`.
    pub fn lease(&mut self, method: &str, lease: &str) -> Value {
        self.request(method, json!({"_meta": modern_meta(), "leaseId": lease}))
    }

    /// Calls a tool for one of several Codex sessions, the way Codex 0.177.4 does in the 2026-07-28 form.
    pub fn send_tool_as(&mut self, lease: &str, thread: &str, name: &str, arguments: Value) -> u64 {
        let mut meta = modern_meta();
        meta["codex/connectionLease"] = json!(lease);
        meta["threadId"] = json!(thread);
        meta["x-codex-turn-metadata"] = json!({"thread_id": thread});
        self.send("tools/call", json!({"name": name, "arguments": arguments, "_meta": meta}))
    }

    pub fn tool_as(&mut self, lease: &str, thread: &str, name: &str, arguments: Value) -> (String, bool) {
        let id = self.send_tool_as(lease, thread, name, arguments);
        self.tool_result(id)
    }

    /// Calls a tool the way Codex does, with the thread id in `_meta`. Returns the text and the error flag.
    pub fn tool(&mut self, name: &str, arguments: Value) -> (String, bool) {
        let id = self.send_tool(name, arguments);
        self.tool_result(id)
    }

    pub fn send_tool(&mut self, name: &str, arguments: Value) -> u64 {
        let meta = json!({"threadId": THREAD, "x-codex-turn-metadata": {"thread_id": THREAD}});
        self.send("tools/call", json!({"name": name, "arguments": arguments, "_meta": meta}))
    }

    /// Calls a tool the way a client other than Codex does, without a thread id.
    pub fn tool_without_thread(&mut self, name: &str, arguments: Value) -> (String, bool) {
        let id = self.send("tools/call", json!({"name": name, "arguments": arguments}));
        self.tool_result(id)
    }

    pub fn tool_result(&mut self, id: u64) -> (String, bool) {
        let result = &self.response(id)["result"];
        (result["content"][0]["text"].as_str().unwrap().to_string(), result["isError"].as_bool().unwrap())
    }

    /// Closes standard input, as Codex does when the session ends, and waits for the exit.
    pub fn close(&mut self) -> bool {
        self.stdin.take();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(status)) = self.child.try_wait() {
                return status.success();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

impl Drop for Cxc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Polls until `check` returns a value, for up to five seconds.
pub fn wait_for<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A stand-in for a Claude Code session: a registry file and a socket that records every line it gets.
pub struct FakeClaude {
    pub socket: PathBuf,
    lines: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}

impl FakeClaude {
    /// Registers a session in `home`, which is the HOME that cxc runs with. `n` names its files.
    /// The record carries the pid of the test process, because cxc lists live processes only.
    pub fn start(home: &Path, n: u32, name: &str) -> FakeClaude {
        use std::os::unix::fs::PermissionsExt;
        let socks = home.join("socks");
        std::fs::create_dir_all(&socks).unwrap();
        std::fs::set_permissions(&socks, std::fs::Permissions::from_mode(0o700)).unwrap();
        let socket = socks.join(format!("c{n}.sock"));
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = lines.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                for line in BufReader::new(conn).lines().map_while(Result::ok) {
                    seen.lock().unwrap().push(serde_json::from_str(&line).unwrap());
                }
            }
        });
        let sessions = home.join(".claude/sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let record = json!({
            "pid": std::process::id(), "sessionId": "5a8c7f8e-0000-4000-8000-000000000000", "cwd": format!("/work/{name}"),
            "name": name, "kind": "interactive", "entrypoint": "cli", "peerProtocol": 1,
            "messagingSocketPath": socket, "status": "idle",
        });
        std::fs::write(sessions.join(format!("{n}.json")), record.to_string()).unwrap();
        FakeClaude { socket, lines }
    }

    pub fn address(&self) -> String {
        format!("uds:{}", self.socket.display())
    }

    pub fn lines(&self) -> Vec<Value> {
        self.lines.lock().unwrap().clone()
    }

    /// Waits until this session has received `count` lines, and returns the last of them.
    pub fn line(&self, count: usize) -> Value {
        wait_for("a line at the fake Claude session", || {
            let lines = self.lines.lock().unwrap();
            (lines.len() >= count).then(|| lines[count - 1].clone())
        })
    }

    /// Sends `body` to a cxc socket in the form Claude Code 2.1.346 writes.
    pub fn say(&self, to: &Path, name: &str, body: &str) {
        let from = self.address();
        let content =
            format!("<cross-session-message from=\"{from}\" from-name=\"{name}\" from-mode=\"prompting\">\n{body}\n</cross-session-message>");
        let line = json!({
            "msgV": 1, "msg_id": "0d6a3c1e-0000-4000-8000-000000000000", "type": "user",
            "message": {"role": "user", "content": content}, "priority": "next", "from": from,
        });
        post(to, &line.to_string());
    }

    /// Sends a delivery report about `msg_id` to a cxc socket.
    pub fn report(&self, to: &Path, msg_id: &str, status: &str, reason: &str) {
        let line = json!({
            "msgV": 1, "type": "control", "from": self.address(), "action": "peer_message_status",
            "status": status, "reason": reason, "orig_msg_id": msg_id,
        });
        post(to, &line.to_string());
    }
}

/// Writes one line to a socket and closes the connection.
pub fn post(socket: &Path, line: &str) {
    let mut conn = std::os::unix::net::UnixStream::connect(socket).unwrap();
    writeln!(conn, "{line}").unwrap();
}

/// The registry file that the cxc process `pid` wrote in `home`, once it is there.
pub fn cxc_record(home: &Path, pid: u32) -> Value {
    let file = home.join(format!(".claude/sessions/{pid}.json"));
    wait_for("the registry file of cxc", || serde_json::from_str(&std::fs::read_to_string(&file).ok()?).ok())
}

/// The registry files that the cxc process `pid` wrote in `home`, as file names and records, sorted by file name.
pub fn cxc_records(home: &Path, pid: u32) -> Vec<(String, Value)> {
    let mut records: Vec<(String, Value)> = std::fs::read_dir(home.join(".claude/sessions"))
        .unwrap()
        .flatten()
        .filter_map(|entry| {
            let record: Value = serde_json::from_str(&std::fs::read_to_string(entry.path()).ok()?).ok()?;
            (record["pid"] == json!(pid) && record["entrypoint"] == "cxc")
                .then(|| (entry.file_name().to_string_lossy().into_owned(), record))
        })
        .collect();
    records.sort_by(|a, b| a.0.cmp(&b.0));
    records
}

/// The socket that the cxc process `pid` listens on.
pub fn cxc_socket(home: &Path, pid: u32) -> PathBuf {
    PathBuf::from(cxc_record(home, pid)["messagingSocketPath"].as_str().unwrap())
}

/// A folder named `name` inside `home`, for cxc to run in. cxc takes its own name from this folder.
pub fn folder(home: &Path, name: &str) -> PathBuf {
    let dir = home.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A stand-in for the `codex` program. It records the arguments of every run.
pub struct FakeCodex {
    pub program: PathBuf,
    runs: PathBuf,
}

impl FakeCodex {
    pub fn new(home: &Path) -> FakeCodex {
        FakeCodex::with_ending(home, "exit 0")
    }

    /// A `codex` that fails the way the real one does for a thread it does not know.
    pub fn failing(home: &Path) -> FakeCodex {
        FakeCodex::with_ending(home, "echo 'Error: thread not found' >&2\nexit 1")
    }

    fn with_ending(home: &Path, ending: &str) -> FakeCodex {
        use std::os::unix::fs::PermissionsExt;
        let (bin, runs) = (home.join("bin"), home.join("codex-runs"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&runs).unwrap();
        let program = bin.join("codex");
        // One session of cxc runs one `codex` at a time, and a test with two sessions waits for each run,
        // so the count of files is a safe sequence number.
        let script = format!(
            "#!/bin/sh\ndir='{}'\nfile=\"$dir/$(printf '%04d' \"$(ls \"$dir\" | wc -l)\")\"\n\
             for arg in \"$@\"; do printf '%s\\000' \"$arg\"; done > \"$file.tmp\"\nmv \"$file.tmp\" \"$file\"\n{ending}\n",
            runs.display()
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        FakeCodex { program, runs }
    }

    /// The arguments of every finished run, oldest first.
    pub fn runs(&self) -> Vec<Vec<String>> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&self.runs).unwrap().flatten().map(|entry| entry.path()).collect();
        files.retain(|file| file.extension().is_none());
        files.sort();
        let arguments = |file: &PathBuf| {
            let text = std::fs::read_to_string(file).unwrap();
            text.split_terminator('\0').map(str::to_string).collect()
        };
        files.iter().map(arguments).collect()
    }

    /// Waits until `count` runs have finished, and returns the arguments of the last of them.
    pub fn run(&self, count: usize) -> Vec<String> {
        wait_for("a run of the fake codex", || {
            let runs = self.runs();
            (runs.len() >= count).then(|| runs[count - 1].clone())
        })
    }

    /// The text of the turn that run number `count` asked for, after a check of the other arguments.
    pub fn turn(&self, count: usize) -> String {
        let arguments = self.run(count);
        assert_eq!(arguments[..4], ["queue", "--thread", THREAD, "--message"]);
        assert_eq!(arguments.len(), 5);
        arguments[4].clone()
    }
}
