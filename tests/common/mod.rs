// SPDX-License-Identifier: Apache-2.0
//! Test helpers: a `cxc mcp` child process driven over its standard input and output.
#![allow(dead_code)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

pub const THREAD: &str = "01a26d57-f522-7061-80cd-b51fcd440fed";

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
}

impl Cxc {
    /// Starts `cxc mcp` with only the given environment, the way Codex starts it with a small one.
    pub fn start(cwd: &Path, env: &[(&str, &Path)]) -> Cxc {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cxc"));
        command.arg("mcp").current_dir(cwd).env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default());
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Cxc { child, stdin, stdout, next_id: 0 }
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

    /// Reads responses until the one with this id arrives.
    pub fn response(&mut self, id: u64) -> Value {
        loop {
            let mut line = String::new();
            assert!(self.stdout.read_line(&mut line).unwrap() > 0, "cxc closed its output before answering request {id}");
            let message: Value = serde_json::from_str(&line).unwrap();
            if message["id"] == json!(id) {
                return message;
            }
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

    /// Calls a tool the way Codex does, with the thread id in `_meta`. Returns the text and the error flag.
    pub fn tool(&mut self, name: &str, arguments: Value) -> (String, bool) {
        let id = self.send_tool(name, arguments);
        self.tool_result(id)
    }

    pub fn send_tool(&mut self, name: &str, arguments: Value) -> u64 {
        let meta = json!({"threadId": THREAD, "x-codex-turn-metadata": {"thread_id": THREAD}});
        self.send("tools/call", json!({"name": name, "arguments": arguments, "_meta": meta}))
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
