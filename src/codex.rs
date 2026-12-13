// SPDX-License-Identifier: Apache-2.0
//! The Codex side: the thread that a tool call belongs to, and `codex queue`, which starts a turn in it.
//!
//! Checked against Codex CLI 0.177.4.

use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// One argument of a command can hold 131072 bytes on Linux.
const MAX_TEXT_BYTES: usize = 100_000;
const QUEUE_TIMEOUT: Duration = Duration::from_secs(30);

/// The id of the Codex thread that made a tool call. Codex sends it with every call and not at startup.
pub fn thread_id(meta: &Value) -> Option<String> {
    // The id becomes an argument of a command, so only the form of a UUID is accepted.
    let is_id = |id: &&str| id.len() == 36 && id.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-');
    let places = [&meta["threadId"], &meta["x-codex-turn-metadata"]["thread_id"]];
    places.into_iter().filter_map(Value::as_str).find(is_id).map(str::to_string)
}

/// The program that `queue` runs: `codex` from the PATH, or the value of `CXC_CODEX_BIN`.
pub fn program() -> std::ffi::OsString {
    std::env::var_os("CXC_CODEX_BIN").filter(|program| !program.is_empty()).unwrap_or_else(|| "codex".into())
}

/// Adds `text` to the thread as input from outside. Codex starts a turn for it at once when the thread
/// is idle, and after the current turn when the thread is busy.
pub fn queue(thread: &str, text: &str) -> Result<(), String> {
    let program = program();
    let mut command = Command::new(&program);
    // The text is one argument and no shell is involved, so nothing in the text is run.
    command.args(["queue", "--thread", thread, "--message", &clip(text)]);
    run(command, QUEUE_TIMEOUT).map(drop).map_err(|e| format!("`{} queue` {e}", Path::new(&program).display()))
}

/// Runs `codex` with these arguments and returns what it printed.
pub fn output(args: &[&str]) -> Result<String, String> {
    let program = program();
    let mut command = Command::new(&program);
    command.args(args);
    run(command, QUEUE_TIMEOUT).map_err(|e| format!("`{} {}` {e}", Path::new(&program).display(), args.join(" ")))
}

/// Cuts a text that is too long for one argument, at a character boundary, and says so in the text.
fn clip(text: &str) -> String {
    if text.len() <= MAX_TEXT_BYTES {
        return text.to_string();
    }
    let mut end = MAX_TEXT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n[cxc cut this text at {MAX_TEXT_BYTES} of {} bytes. Ask the sender for the rest in smaller parts.]",
        &text[..end],
        text.len()
    )
}

/// Reads a pipe of a child to its end on another thread, so that the child never waits for a reader.
fn collect(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Runs a command to its end and returns what it printed. On failure the error holds the last lines
/// that the command wrote to its error output.
fn run(mut command: Command, timeout: Duration) -> Result<String, String> {
    // The standard output of cxc is the connection to Codex, so the child must not write to it.
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // A registration changes the file mode mask of the process for a moment, and a child would keep it.
    let unmasked = crate::claude::MASK_LOCK.lock().unwrap();
    let child = command.spawn();
    drop(unmasked);
    let mut child = child.map_err(|e| format!("could not start: {e}"))?;
    let (printed, errors) = (collect(child.stdout.take()), collect(child.stderr.take()));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("did not finish in {} seconds", timeout.as_secs_f32()));
            }
            Err(e) => return Err(format!("could not be waited for: {e}")),
        }
    };
    if status.success() {
        return Ok(printed.join().unwrap_or_default());
    }
    let errors = errors.join().unwrap_or_default();
    let mut last: Vec<&str> = errors.lines().map(str::trim).filter(|line| !line.is_empty()).rev().take(3).collect();
    last.reverse();
    Err(format!("failed with {status}: {}", if last.is_empty() { "it wrote no error text".into() } else { last.join(" | ") }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "01a26d57-f522-7061-80cd-b51fcd440fed";

    #[test]
    fn thread_id_comes_from_either_place_codex_puts_it() {
        assert_eq!(thread_id(&json!({"threadId": ID})).as_deref(), Some(ID));
        assert_eq!(thread_id(&json!({"x-codex-turn-metadata": {"thread_id": ID}})).as_deref(), Some(ID));
        assert_eq!(thread_id(&json!({"threadId": 7, "x-codex-turn-metadata": {"thread_id": ID}})).as_deref(), Some(ID));
    }

    #[test]
    fn thread_id_must_look_like_an_id() {
        assert_eq!(thread_id(&Value::Null), None);
        assert_eq!(thread_id(&json!({"threadId": "--help"})), None);
        assert_eq!(thread_id(&json!({"threadId": "my thread name that is thirty-six chars"})), None);
    }

    #[test]
    fn clip_cuts_long_text_at_a_character_boundary() {
        assert_eq!(clip("short"), "short");
        let long = "é".repeat(60_000);
        let cut = clip(&long);
        assert!(cut.starts_with(&"é".repeat(50_000)));
        assert!(
            cut.ends_with("[cxc cut this text at 100000 of 120000 bytes. Ask the sender for the rest in smaller parts.]"),
            "{}",
            &cut[99_990..]
        );
        assert!(cut.len() < 100_200);
    }

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn run_reports_success_failure_and_a_missing_program() {
        assert_eq!(run(sh("echo printed; echo ignored >&2"), Duration::from_secs(5)), Ok("printed\n".into()));
        let failed = run(sh("echo one >&2; echo; echo two >&2; echo three >&2; echo four >&2; exit 3"), Duration::from_secs(5));
        assert_eq!(failed, Err("failed with exit status: 3: two | three | four".into()));
        assert_eq!(run(sh("exit 1"), Duration::from_secs(5)), Err("failed with exit status: 1: it wrote no error text".into()));
        let missing = run(Command::new("/nonexistent/codex"), Duration::from_secs(5)).unwrap_err();
        assert!(missing.starts_with("could not start: "), "{missing}");
    }

    #[test]
    fn run_stops_a_command_that_takes_too_long() {
        let start = Instant::now();
        assert_eq!(run(sh("sleep 30"), Duration::from_millis(200)), Err("did not finish in 0.2 seconds".into()));
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
