// SPDX-License-Identifier: Apache-2.0
//! Claude Code's local peer messaging: the session registry, the inbox sockets and the message lines.
//!
//! Anthropic documents the inbox socket, but not the registry files or the format of a message line.
//! Everything that a Claude Code update can change is in this file. Checked against Claude Code 2.1.346.

use serde_json::{json, Value};
use std::ffi::{CString, OsString};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TAG: &str = "cross-session-message";
/// Claude Code caps one message at 1 MiB, so a valid line always fits.
const MAX_CONNECTION_BYTES: u64 = 2 * 1024 * 1024;
/// Claude Code's receiver on macOS can lose the last line when the sender closes at once.
const HALF_CLOSE_DELAY: Duration = Duration::from_millis(150);
/// The value of `entrypoint` in the registry file that cxc writes.
const ENTRYPOINT: &str = "cxc";

/// A live session from the registry.
pub struct Session {
    pub name: String,
    pub cwd: String,
    pub status: String,
    pub socket: PathBuf,
    /// True for a Claude Code session.
    pub claude: bool,
    /// True for a Codex session that cxc registered. Any other program that registered itself has neither flag.
    pub codex: bool,
    pub pid_domain: Option<String>,
}

impl Session {
    /// A session that cxc lists and sends to.
    pub fn known(&self) -> bool {
        self.claude || self.codex
    }

    pub fn kind(&self) -> &'static str {
        if self.claude {
            "Claude Code"
        } else {
            "Codex"
        }
    }
}

/// One line received on cxc's socket.
#[derive(Debug, PartialEq)]
pub enum Line {
    Message { from: String, from_name: Option<String>, text: String },
    Status { status: String, reason: Option<String>, msg_id: Option<String> },
}

// ---------------------------------------------------------------------------------------------
// Addresses and message lines
// ---------------------------------------------------------------------------------------------

/// The address form Claude Code uses for a socket path: `uds:` and the path, with every byte
/// outside `[A-Za-z0-9:_/.-]` written as `%XX`.
pub fn address(path: &Path) -> String {
    let mut out = String::from("uds:");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b":_/.-".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The socket path of a `uds:` address.
pub fn path_of(address: &str) -> Option<PathBuf> {
    let text = address.strip_prefix("uds:")?.as_bytes();
    let mut bytes = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == b'%' {
            let hex = std::str::from_utf8(text.get(i + 1..i + 3)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            bytes.push(text[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

/// One message line for a session's inbox. cxc states no permission mode (`from-mode`) and sends no
/// auth line, so the receiving session applies its normal rules for a message from outside.
pub fn frame(from: &str, from_name: &str, body: &str, msg_id: &str) -> String {
    let name: String = from_name.chars().filter(|c| !"\"<>\n\r".contains(*c)).collect();
    let body = body.replace(&format!("</{TAG}"), &format!("<\\/{TAG}"));
    let content = format!("<{TAG} from=\"{from}\" from-name=\"{name}\">\n{body}\n</{TAG}>");
    json!({
        "msgV": 1, "msg_id": msg_id, "type": "user", "priority": "next", "from": from,
        "message": {"role": "user", "content": content},
    })
    .to_string()
}

/// Splits `<cross-session-message key="value" ...>\nbody\n</cross-session-message>`.
fn unwrap(content: &str) -> Option<(Vec<(&str, &str)>, &str)> {
    let rest = content.trim_end().strip_prefix('<')?.strip_prefix(TAG)?;
    let end = rest.find(">\n")?;
    let body = rest[end + 2..].strip_suffix('>')?.strip_suffix(TAG)?.strip_suffix("\n</")?;
    let mut attributes = Vec::new();
    let mut tag = &rest[..end];
    while let Some(equals) = tag.find("=\"") {
        let value = &tag[equals + 2..];
        let close = value.find('"')?;
        attributes.push((tag[..equals].trim(), &value[..close]));
        tag = &value[close + 1..];
    }
    Some((attributes, body))
}

/// Reads one line from cxc's socket. Auth lines and anything unknown give `None`.
pub fn parse_line(line: &str) -> Option<Line> {
    let value: Value = serde_json::from_str(line).ok()?;
    let text = |key: &str| value[key].as_str().map(str::to_string);
    match value["type"].as_str()? {
        "user" => {
            let content = value["message"]["content"].as_str()?;
            let (attributes, body) = unwrap(content).unwrap_or((Vec::new(), content));
            let attribute = |key: &str| attributes.iter().find(|(k, _)| *k == key).map(|(_, v)| v.to_string());
            Some(Line::Message {
                from: attribute("from").or_else(|| text("from"))?,
                from_name: attribute("from-name"),
                text: body.to_string(),
            })
        }
        "control" if value["action"] == "peer_message_status" => Some(Line::Status {
            status: text("status")?,
            reason: text("reason").or_else(|| text("status_detail")).or_else(|| text("drop_reason")),
            msg_id: text("orig_msg_id"),
        }),
        _ => None,
    }
}

/// A random id in the UUID form that Claude Code uses for `msg_id`.
pub fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut bytes = [0u8; 16];
    if fs::File::open("/dev/urandom").and_then(|mut source| source.read_exact(&mut bytes)).is_err() {
        // The id only has to differ from the other ids of this process.
        let unique = (u128::from(now_ms()) << 64)
            | (u128::from(std::process::id()) << 32)
            | u128::from(COUNTER.fetch_add(1, Ordering::SeqCst));
        bytes = unique.to_be_bytes();
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

/// Writes one line to a session's inbox socket.
pub fn send_line(socket: &Path, line: &str) -> Result<(), String> {
    // Claude Code makes the same check before it sends: a link could lead to another program's socket.
    let meta = fs::symlink_metadata(socket).map_err(|e| format!("cannot inspect {}: {e}", socket.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!("{} is a symbolic link", socket.display()));
    }
    let mut conn = UnixStream::connect(socket).map_err(|e| format!("could not connect to {}: {e}", socket.display()))?;
    let _ = conn.set_write_timeout(Some(Duration::from_secs(5)));
    conn.write_all(format!("{line}\n").as_bytes()).map_err(|e| format!("could not write to {}: {e}", socket.display()))?;
    std::thread::sleep(HALF_CLOSE_DELAY);
    let _ = conn.shutdown(std::net::Shutdown::Write);
    let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
    let mut sink = [0u8; 256];
    while matches!(conn.read(&mut sink), Ok(n) if n > 0) {}
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------------------------

/// The folder of Claude Code's registry files. `None` without an absolute `CLAUDE_CONFIG_DIR` or `HOME`,
/// because a path relative to the working folder could be a folder that someone else prepared.
pub fn registry_dir() -> Option<PathBuf> {
    let absolute = |key: &str| std::env::var_os(key).map(PathBuf::from).filter(|dir| dir.is_absolute());
    let config = absolute("CLAUDE_CONFIG_DIR").or_else(|| Some(absolute("HOME")?.join(".claude")))?;
    Some(config.join("sessions"))
}

/// The start time of a process, in the form Claude Code records as `procStart`.
pub fn proc_start(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        // Field 22 of /proc/<pid>/stat. Field 2 can contain spaces, so count from its closing bracket.
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        stat[stat.rfind(')')? + 2..].split(' ').nth(19).map(str::to_string)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let output = std::process::Command::new("ps")
            .args(["-o", "lstart=", "-p", &pid.to_string()])
            .env("LC_ALL", "C")
            .env("TZ", "UTC")
            .output()
            .ok()?;
        let start = String::from_utf8_lossy(&output.stdout).trim().to_string();
        (!start.is_empty()).then_some(start)
    }
}

/// The `pidDomain` Claude Code stamps on registry files. It ignores files from another domain,
/// which keeps a container and its host apart. Off Linux cxc copies the value of a live session instead.
fn pid_domain() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let machine = fs::read_to_string("/etc/machine-id").ok()?;
        let namespace = fs::read_link("/proc/self/ns/pid").ok()?;
        Some(format!("linux:{}:{}", machine.trim(), namespace.to_string_lossy()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn same_start(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

/// A registry file is live when its process runs and started at the recorded time,
/// so a process id that the system gave to another program does not count.
fn alive(pid: u32, recorded_start: Option<&str>) -> bool {
    let Some(pid_t) = libc::pid_t::try_from(pid).ok().filter(|pid| *pid > 0) else { return false };
    let running = unsafe { libc::kill(pid_t, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    running
        && match (recorded_start, proc_start(pid)) {
            (Some(recorded), Some(actual)) => same_start(recorded, &actual),
            _ => true,
        }
}

/// Every parsed registry file with its path, live or not.
fn records() -> Vec<(PathBuf, Value)> {
    let Some(Ok(dir)) = registry_dir().map(fs::read_dir) else { return Vec::new() };
    dir.flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let stem = name.to_str().and_then(|n| n.strip_suffix(".json")).unwrap_or("");
            !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_digit())
        })
        .filter_map(|entry| {
            let record: Value = serde_json::from_str(&fs::read_to_string(entry.path()).ok()?).ok()?;
            (record["pid"].is_u64() && record["messagingSocketPath"].is_string()).then(|| (entry.path(), record))
        })
        .collect()
}

/// The number of registry files of running processes that name no socket, so cxc cannot reach them.
/// When every file is like that, a Claude Code update has probably changed the format.
pub fn records_without_socket() -> usize {
    let Some(Ok(dir)) = registry_dir().map(fs::read_dir) else { return 0 };
    let records = dir.flatten().filter(|entry| entry.path().extension().is_some_and(|extension| extension == "json"));
    let records = records.filter_map(|entry| serde_json::from_str::<Value>(&fs::read_to_string(entry.path()).ok()?).ok());
    records.filter(|record| !record["messagingSocketPath"].is_string() && alive(pid_of(record), None)).count()
}

/// True when the registry lists Claude Code sessions of another pid domain. This process cannot see their processes,
/// which is the case inside a sandbox or a container that shares the home folder.
pub fn sessions_out_of_sight() -> bool {
    records().iter().any(|(_, record)| record["kind"].is_string() && record["entrypoint"] != ENTRYPOINT && !same_domain(record))
}

fn pid_of(record: &Value) -> u32 {
    record["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok()).unwrap_or(0)
}

/// False for a registry file from another container or host, where its process id means another process.
fn same_domain(record: &Value) -> bool {
    match (pid_domain(), record["pidDomain"].as_str()) {
        (Some(mine), Some(theirs)) => mine == theirs,
        _ => true,
    }
}

/// The live sessions, sorted by name. One cxc process can serve several Codex sessions, so the sessions
/// that this process registered are in the list as well, and a caller leaves out its own.
pub fn sessions() -> Vec<Session> {
    let text = |record: &Value, key: &str| record[key].as_str().unwrap_or("").to_string();
    let mut live: Vec<Session> = records()
        .into_iter()
        .filter(|(_, record)| same_domain(record) && alive(pid_of(record), record["procStart"].as_str()))
        .map(|(_, record)| Session {
            name: text(&record, "name"),
            cwd: text(&record, "cwd"),
            status: text(&record, "status"),
            socket: PathBuf::from(text(&record, "messagingSocketPath")),
            claude: record["kind"].is_string() && record["entrypoint"] != ENTRYPOINT,
            codex: record["entrypoint"] == ENTRYPOINT,
            pid_domain: record["pidDomain"].as_str().map(str::to_string),
        })
        .collect();
    live.sort_by(|a, b| a.name.cmp(&b.name));
    live
}

/// The file name of the socket of the cxc process `pid`, for its registration number `index`. The prefix
/// tells a later cxc which leftover sockets in Claude Code's folder are its own.
fn socket_name(pid: u32, index: u32) -> String {
    match index {
        0 => format!("cxc-{pid}.sock"),
        _ => format!("cxc-{pid}-{index}.sock"),
    }
}

/// The name of the registry file for registration number `index` of the process `pid`. Claude Code 2.1.346
/// lists only files whose names are all digits, and it listed a file with a longer number while the process
/// in its `pid` field ran. The first registration has the name Claude Code itself uses. The seven digits put
/// a later one above every process id.
fn registry_name(pid: u32, index: u32) -> String {
    match index {
        0 => format!("{pid}.json"),
        _ => format!("{pid}{index:07}.json"),
    }
}

/// The process id in the name of a socket that a cxc made, `cxc-<pid>.sock` or `cxc-<pid>-<number>.sock`.
fn socket_owner(name: &str) -> Option<u32> {
    let mut parts = name.strip_prefix("cxc-")?.strip_suffix(".sock")?.split('-');
    let (pid, index) = (parts.next()?, parts.next());
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    (digits(pid) && index.map_or(true, digits) && parts.next().is_none()).then(|| pid.parse().ok())?
}

/// Removes the registry files that an earlier cxc left behind when it was killed.
fn remove_stale_records() {
    for (file, record) in records() {
        let pid = pid_of(&record);
        let from_cxc = record["entrypoint"] == ENTRYPOINT && same_domain(&record);
        if from_cxc && !alive(pid, record["procStart"].as_str()) {
            let _ = fs::remove_file(file);
        }
    }
}

/// Removes the sockets that an earlier cxc left behind when it was killed. They are found by name,
/// because Claude Code removes the registry file of a dead process itself and leaves the socket.
fn remove_stale_sockets(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let pid = entry.file_name().to_str().and_then(socket_owner);
        // An earlier process can have had the id of this one, and then only the connection tells its socket apart.
        let dead = pid.is_some_and(|pid| pid == std::process::id() || !alive(pid, None));
        // A socket that still accepts connections belongs to a running cxc, for example one in a container.
        if dead && UnixStream::connect(entry.path()).is_err() {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Finds the session that `to` names: a session name, or a `uds:` address.
pub fn resolve<'a>(to: &str, live: &'a [Session]) -> Result<&'a Session, String> {
    let known: Vec<&Session> = live.iter().filter(|s| s.known()).collect();
    if let Some(path) = path_of(to) {
        return known.into_iter().find(|s| s.socket == path).ok_or(format!("No live session has the address {to}."));
    }
    let named: Vec<&Session> = known.iter().copied().filter(|s| s.name == to).collect();
    match named.len() {
        1 => Ok(named[0]),
        0 => {
            let names: Vec<String> = known.iter().filter(|s| !s.name.is_empty()).map(|s| format!("\"{}\"", s.name)).collect();
            Err(if names.is_empty() {
                format!("No live session is named \"{to}\". No other sessions are running.")
            } else {
                format!("No live session is named \"{to}\". Sessions: {}.", names.join(", "))
            })
        }
        _ => {
            let choices: Vec<String> = named.iter().map(|s| format!("{} ({})", address(&s.socket), s.cwd)).collect();
            Err(format!("Several sessions are named \"{to}\". Use one of their addresses as `to`: {}.", choices.join("; ")))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// cxc's own registration
// ---------------------------------------------------------------------------------------------

/// Lowercase letters, digits and dashes, like the names Claude Code gives its sessions.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    out[..out.len().min(40)].trim_end_matches('-').to_string()
}

/// `codex-<folder>`, followed by the words for the work of the session when Codex has given some.
/// Claude Code shows a peer by its name alone, so the name has to tell sessions in one folder apart.
pub fn peer_name(folder: &str, work: Option<&str>) -> String {
    let mut name = "codex".to_string();
    for part in [folder, work.unwrap_or("")] {
        let part = slug(part);
        if !part.is_empty() {
            name.push('-');
            name += &part;
        }
    }
    name
}

/// `base`, or `base-2`, `base-3` and so on, whichever no live session uses.
pub fn unique_name(base: &str, live: &[Session]) -> String {
    let taken = |name: &str| live.iter().any(|s| s.name == name);
    if !taken(base) {
        return base.to_string();
    }
    (2..).map(|n| format!("{base}-{n}")).find(|name| !taken(name)).unwrap()
}

/// The folder that the live Claude Code sessions listen in. cxc listens in the same folder.
/// Without a Claude Code session, the folder of the Codex sessions that registered earlier serves.
pub fn socket_dir(live: &[Session]) -> Option<PathBuf> {
    let dirs = |claude: bool| -> Vec<&Path> {
        live.iter().filter(|s| s.known() && s.claude == claude).filter_map(|s| s.socket.parent()).collect()
    };
    let dirs = Some(dirs(true)).filter(|dirs| !dirs.is_empty()).unwrap_or_else(|| dirs(false));
    dirs.iter().max_by_key(|dir| dirs.iter().filter(|d| d == dir).count()).map(|dir| dir.to_path_buf())
}

pub fn check_private(dir: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(dir).map_err(|e| format!("cannot inspect {}: {e}", dir.display()))?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::getuid() } || meta.mode() & 0o077 != 0 {
        return Err(format!("{} is not a private folder of this user", dir.display()));
    }
    Ok(())
}

// Paths for the signal handler, which may only call functions that are safe inside a signal handler.
// Each registration holds two places, for its socket and its registry file, until it closes.
static PATHS: [AtomicPtr<libc::c_char>; 128] = [const { AtomicPtr::new(std::ptr::null_mut()) }; 128];
/// The number of the next registration of this process. The lock also keeps two registrations apart.
static NEXT_REGISTRATION: Mutex<u32> = Mutex::new(0);
/// Held while the file mode mask is changed and while a child process starts, so that no child gets that mask.
pub static MASK_LOCK: Mutex<()> = Mutex::new(());

/// Puts `path` where the signal handler finds it, and returns the place. `None` when all places are taken,
/// and then a later cxc removes the file if a signal ends this process.
fn remember(path: &Path) -> Option<usize> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?.into_raw();
    let free = |slot: &AtomicPtr<libc::c_char>| {
        slot.compare_exchange(std::ptr::null_mut(), path, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    };
    PATHS.iter().position(free)
}

extern "C" fn remove_and_exit(_signal: libc::c_int) {
    for path in &PATHS {
        let path = path.load(Ordering::SeqCst);
        if !path.is_null() {
            unsafe { libc::unlink(path) };
        }
    }
    unsafe { libc::_exit(0) }
}

/// Makes INT, TERM and HUP remove cxc's sockets and registry files before the process ends.
pub fn remove_on_signal() {
    let handler = remove_and_exit as extern "C" fn(libc::c_int) as *const () as libc::sighandler_t;
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(signal, handler) };
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// cxc's registration as a peer of the Claude Code sessions.
pub struct Peer {
    pub socket: PathBuf,
    registry_file: PathBuf,
    folder: String,
    /// The registry file as written. `rename` writes it again with another name.
    record: Mutex<Value>,
    /// The places of the two files in `PATHS`.
    remembered: Vec<usize>,
    closed: Arc<AtomicBool>,
}

impl Peer {
    /// Listens on a socket beside the Claude Code sockets and writes a registry file, so that
    /// `ListAgents` shows this process and `SendMessage` reaches it. `on_line` runs for every line received,
    /// with the number of its connection. Each connection has its own thread, so lines of two connections
    /// can reach `on_line` in either order, and the number says which connection came first.
    pub fn register(cwd: &Path, work: Option<&str>, on_line: impl Fn(u64, Line) + Send + Sync + 'static) -> Result<Peer, String> {
        // Codex can serve several of its sessions with one cxc process, and each of them registers here.
        let mut next = NEXT_REGISTRATION.lock().unwrap();
        let index = *next;
        remove_stale_records();
        let live = sessions();
        let dir = socket_dir(&live)
            .ok_or("no Claude Code session is running on this machine, and cxc takes the folder for its socket from one")?;
        check_private(&dir)?;
        remove_stale_sockets(&dir);

        let pid = std::process::id();
        // Everything that can fail comes before the socket, so that a failure leaves no socket behind.
        let started = proc_start(pid).ok_or("cannot read the start time of this process")?;
        let registry_file = registry_dir().ok_or("HOME is not set")?.join(registry_name(pid, index));
        let socket = dir.join(socket_name(pid, index));
        if fs::symlink_metadata(&socket).is_ok() {
            if UnixStream::connect(&socket).is_ok() {
                return Err(format!("another process is listening on {}", socket.display()));
            }
            fs::remove_file(&socket).map_err(|e| format!("cannot remove the old {}: {e}", socket.display()))?;
        }
        // With this mask the socket is private from the moment it exists.
        let masked = MASK_LOCK.lock().unwrap();
        let mask = unsafe { libc::umask(0o177) };
        let listener = UnixListener::bind(&socket);
        unsafe { libc::umask(mask) };
        drop(masked);
        let listener = listener.map_err(|e| format!("cannot listen on {}: {e}", socket.display()))?;

        let folder = cwd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let name = unique_name(&peer_name(&folder, work), &live);
        let now = now_ms();
        // No `kind`: Claude Code lists the peer without it, and the field marks Claude Code's own sessions.
        let mut record = json!({
            "pid": pid, "cwd": cwd.to_string_lossy(), "name": name, "nameSource": "user", "nameSince": now, "startedAt": now,
            "procStart": started,
            "peerProtocol": 1, "peerFeatures": [],
            "entrypoint": ENTRYPOINT, "version": concat!("cxc/", env!("CARGO_PKG_VERSION")),
            "messagingSocketPath": socket.to_string_lossy(), "status": "idle", "updatedAt": now, "statusUpdatedAt": now,
        });
        let domain = pid_domain().or_else(|| live.iter().filter(|s| s.known()).find_map(|s| s.pid_domain.clone()));
        if let Some(domain) = domain {
            record["pidDomain"] = json!(domain);
        }
        let written = write_private(&registry_file, &record.to_string());
        if let Err(e) = written {
            let _ = fs::remove_file(&socket);
            return Err(format!("cannot write {}: {e}", registry_file.display()));
        }
        let remembered = [&socket, &registry_file].into_iter().filter_map(|path| remember(path)).collect();
        *next += 1;
        drop(next);

        let on_line = Arc::new(on_line);
        let closed = Arc::new(AtomicBool::new(false));
        let ended = closed.clone();
        std::thread::spawn(move || {
            for (number, conn) in (0u64..).zip(listener.incoming()) {
                // `close` connects once, so that this thread ends and the listener closes with it.
                if ended.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(conn) = conn else {
                    // For example too many open files. Wait, so that the loop does not spin.
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                };
                let on_line = on_line.clone();
                std::thread::spawn(move || {
                    // Claude Code also connects and closes without sending anything, to see whether the peer is live.
                    let _ = conn.set_read_timeout(Some(Duration::from_secs(30)));
                    for line in BufReader::new(conn.take(MAX_CONNECTION_BYTES)).lines().map_while(Result::ok) {
                        if let Some(line) = parse_line(&line) {
                            on_line(number, line);
                        }
                    }
                });
            }
        });
        Ok(Peer { socket, registry_file, folder, record: Mutex::new(record), remembered, closed })
    }

    pub fn name(&self) -> String {
        self.record.lock().unwrap()["name"].as_str().unwrap_or_default().to_string()
    }

    /// Names the session after `work`. Claude Code reads the registry file each time it lists or sends,
    /// so it uses the new name from then on.
    pub fn rename(&self, work: &str) -> Result<(), String> {
        let mut record = self.record.lock().unwrap();
        // Without this session in the list, a name that only this session holds counts as free.
        let mut others = sessions();
        others.retain(|session| session.socket != self.socket);
        let name = unique_name(&peer_name(&self.folder, Some(work)), &others);
        if record["name"] == name.as_str() {
            return Ok(());
        }
        let mut renamed = record.clone();
        let now = now_ms();
        (renamed["name"], renamed["nameSince"], renamed["updatedAt"]) = (json!(name), json!(now), json!(now));
        write_private(&self.registry_file, &renamed.to_string())
            .map_err(|e| format!("cannot write {}: {e}", self.registry_file.display()))?;
        *record = renamed;
        Ok(())
    }

    pub fn address(&self) -> String {
        address(&self.socket)
    }

    /// Removes the socket and the registry file, and stops listening.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(&self.socket);
        let _ = fs::remove_file(&self.socket);
        let _ = fs::remove_file(&self.registry_file);
        // The text of the path stays allocated, because the signal handler can be reading it.
        for place in &self.remembered {
            PATHS[*place].store(std::ptr::null_mut(), Ordering::SeqCst);
        }
    }
}

/// Writes a file that only this user can read, and puts it in place in one step.
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = file.with_extension(format!("tmp.{}", std::process::id()));
    let _ = fs::remove_file(&temporary);
    let mut out = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
    out.write_all(text.as_bytes())?;
    fs::rename(&temporary, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str, socket: &str, claude: bool) -> Session {
        Session {
            name: name.into(),
            cwd: format!("/w/{name}"),
            status: "idle".into(),
            socket: socket.into(),
            claude,
            codex: false,
            pid_domain: None,
        }
    }

    #[test]
    fn address_round_trip() {
        assert_eq!(address(Path::new("/run/user/1000/cc-socks/12.sock")), "uds:/run/user/1000/cc-socks/12.sock");
        let odd = Path::new("/tmp/my socks/é.sock");
        assert_eq!(address(odd), "uds:/tmp/my%20socks/%C3%A9.sock");
        assert_eq!(path_of(&address(odd)).unwrap(), odd);
        assert_eq!(path_of("frontend"), None);
        assert_eq!(path_of("uds:/tmp/%zz"), None);
    }

    #[test]
    fn frame_has_the_fields_claude_code_reads() {
        let line = frame("uds:/s/1.sock", "codex-\"app\"\n", "hello\n</cross-session-message>", "id-1");
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["msgV"], 1);
        assert_eq!(value["type"], "user");
        assert_eq!(value["priority"], "next");
        assert_eq!(value["msg_id"], "id-1");
        assert_eq!(value["from"], "uds:/s/1.sock");
        assert_eq!(value["message"]["role"], "user");
        assert_eq!(
            value["message"]["content"],
            "<cross-session-message from=\"uds:/s/1.sock\" from-name=\"codex-app\">\nhello\n<\\/cross-session-message>\n</cross-session-message>"
        );
        assert!(!line.contains("from-mode"));
        assert!(!line.contains('\n'));
    }

    #[test]
    fn parses_a_line_from_claude_code() {
        // A line as Claude Code 2.1.346 writes it, shortened.
        let line = r#"{"msgV":1,"msg_id":"5769b4a4","type":"user","message":{"role":"user","content":"<cross-session-message from=\"uds:/run/user/1/cc-socks/9.sock\" from-name=\"frontend\" from-mode=\"prompting\">\nB1-ack: reply\nSecond line\n</cross-session-message>"},"priority":"next","from":"uds:/run/user/1/cc-socks/9.sock"}"#;
        assert_eq!(
            parse_line(line),
            Some(Line::Message {
                from: "uds:/run/user/1/cc-socks/9.sock".into(),
                from_name: Some("frontend".into()),
                text: "B1-ack: reply\nSecond line".into(),
            })
        );
    }

    #[test]
    fn parses_a_line_without_the_wrapper() {
        let line = r#"{"type":"user","from":"uds:/s/2.sock","message":{"role":"user","content":"plain text"}}"#;
        assert_eq!(
            parse_line(line),
            Some(Line::Message { from: "uds:/s/2.sock".into(), from_name: None, text: "plain text".into() })
        );
    }

    #[test]
    fn parses_a_delivery_report() {
        let line =
            r#"{"type":"control","action":"peer_message_status","status":"held","reason":"needs approval","orig_msg_id":"m1"}"#;
        assert_eq!(
            parse_line(line),
            Some(Line::Status { status: "held".into(), reason: Some("needs approval".into()), msg_id: Some("m1".into()) })
        );
    }

    #[test]
    fn a_delivery_report_takes_its_reason_from_any_of_three_fields() {
        let line = r#"{"msgV":1,"type":"control","from":"uds:/s/2.sock","action":"peer_message_status","status":"dropped","drop_reason":"queue full","orig_msg_id":"m2"}"#;
        assert_eq!(
            parse_line(line),
            Some(Line::Status { status: "dropped".into(), reason: Some("queue full".into()), msg_id: Some("m2".into()) })
        );
    }

    #[test]
    fn new_ids_are_uuids_and_differ() {
        let (a, b) = (new_id(), new_id());
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(a.split('-').map(str::len).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
        assert_eq!(&a[14..15], "4");
    }

    #[test]
    fn ignores_auth_lines_and_other_input() {
        assert_eq!(parse_line(r#"{"type":"auth","token":"secret"}"#), None);
        assert_eq!(parse_line(r#"{"type":"control","action":"other"}"#), None);
        assert_eq!(parse_line("not json"), None);
        assert_eq!(parse_line("[]"), None);
    }

    #[test]
    fn peer_name_has_the_folder_and_the_work() {
        assert_eq!(peer_name("My App", None), "codex-my-app");
        assert_eq!(peer_name("My App", Some("Scheduler flake!")), "codex-my-app-scheduler-flake");
        assert_eq!(peer_name("", Some("??")), "codex");
        assert_eq!(peer_name("app", Some(&"x".repeat(60))).len(), "codex-app-".len() + 40);
    }

    #[test]
    fn file_names_of_a_second_registration() {
        assert_eq!((socket_name(4242, 0), registry_name(4242, 0)), ("cxc-4242.sock".into(), "4242.json".into()));
        assert_eq!((socket_name(4242, 3), registry_name(4242, 3)), ("cxc-4242-3.sock".into(), "42420000003.json".into()));
        // Above the highest process id of Linux, so the name is never that of another process.
        assert!(registry_name(1, 1).strip_suffix(".json").unwrap().parse::<u64>().unwrap() > 4_194_304);
        assert_eq!(socket_owner("cxc-4242.sock"), Some(4242));
        assert_eq!(socket_owner("cxc-4242-3.sock"), Some(4242));
        for other in
            ["4242.sock", "cxc-.sock", "cxc-+42.sock", "cxc-42-.sock", "cxc-42-3-1.sock", "cxc-42.sock.bak", "cxc-x.sock"]
        {
            assert_eq!(socket_owner(other), None, "{other}");
        }
    }

    #[test]
    fn slug_and_unique_name() {
        assert_eq!(slug("My App_v2"), "my-app-v2");
        assert_eq!(slug("--kubernetes--"), "kubernetes");
        assert_eq!(slug("日本"), "");
        assert_eq!(slug(&"a".repeat(60)).len(), 40);
        let live = [session("codex-app", "/s/1.sock", false), session("codex-app-2", "/s/2.sock", false)];
        assert_eq!(unique_name("codex-app", &live), "codex-app-3");
        assert_eq!(unique_name("codex-other", &live), "codex-other");
    }

    #[test]
    fn resolve_by_name_and_address() {
        let live = [
            session("frontend", "/s/1.sock", true),
            session("dup", "/s/2.sock", true),
            session("dup", "/s/3.sock", true),
            session("codex-app", "/s/4.sock", false),
        ];
        assert_eq!(resolve("frontend", &live).unwrap().socket, Path::new("/s/1.sock"));
        assert_eq!(resolve("uds:/s/3.sock", &live).unwrap().socket, Path::new("/s/3.sock"));
        let several = resolve("dup", &live).err().unwrap();
        assert!(several.contains("uds:/s/2.sock") && several.contains("uds:/s/3.sock"), "{several}");
        let missing = resolve("nobody", &live).err().unwrap();
        assert!(missing.contains("\"frontend\""), "{missing}");
        // A program that is neither Claude Code nor cxc does not resolve. A Codex session of cxc does.
        assert!(resolve("codex-app", &live).is_err());
        assert!(resolve("uds:/s/4.sock", &live).is_err());
        let codex = Session { codex: true, ..session("codex-api", "/s/5.sock", false) };
        assert_eq!(resolve("codex-api", &[codex]).unwrap().socket, Path::new("/s/5.sock"));
    }

    #[test]
    fn socket_dir_is_the_folder_most_claude_sessions_use() {
        let live = [
            session("a", "/run/user/1/cc-socks/1.sock", true),
            session("b", "/run/user/1/cc-socks/2.sock", true),
            session("c", "/tmp/cc-socks/3.sock", true),
            session("codex-x", "/elsewhere/4.sock", false),
        ];
        assert_eq!(socket_dir(&live).unwrap(), Path::new("/run/user/1/cc-socks"));
        // A program that is neither Claude Code nor cxc gives no folder. A Codex session of cxc does, when no Claude Code runs.
        assert_eq!(socket_dir(&live[3..]), None);
        let codex = Session { codex: true, ..session("codex-y", "/run/user/1/cc-socks/cxc-5.sock", false) };
        assert_eq!(socket_dir(&[codex]).unwrap(), Path::new("/run/user/1/cc-socks"));
    }

    #[test]
    fn a_process_with_another_start_time_is_not_alive() {
        let me = std::process::id();
        let start = proc_start(me).unwrap();
        assert!(alive(me, Some(&start)));
        assert!(alive(me, None));
        assert!(!alive(me, Some("not the start time")));
        assert!(!alive(0, None));
    }
}
