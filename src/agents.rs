// SPDX-License-Identifier: Apache-2.0
//! The block that `cxc setup --agents-md` keeps in the AGENTS.md of the Codex home folder.
//!
//! Codex tells its models not to send a message to others without explicit authorization, and a model takes
//! that authorization from the user and not from the text of a tool. AGENTS.md holds the user's own
//! instructions, so the permission to answer another session has weight there. Checked against Codex CLI 0.177.4.

use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const BEGIN: &str = "<!-- cxc begin";
const END: &str = "<!-- cxc end -->";
/// Codex reads this file of its home folder in place of AGENTS.md when it has text.
const OVERRIDE: &str = "AGENTS.override.md";

/// What the instruction file holds for cxc.
#[derive(Debug, PartialEq)]
pub enum Found {
    /// No block.
    Nothing,
    /// The block that this version writes, with or without the waiver of `--trust-sessions`.
    Block { trust: bool },
    /// A block with another text: an earlier version wrote it, or someone changed it.
    OtherBlock,
}

/// The AGENTS.md of the Codex home folder, which is `CODEX_HOME` or `~/.codex`.
pub fn path() -> Option<PathBuf> {
    let home = std::env::var_os("CODEX_HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
    let home =
        home.or_else(|| std::env::var_os("HOME").filter(|home| !home.is_empty()).map(|home| PathBuf::from(home).join(".codex")));
    home.map(|home| home.join("AGENTS.md"))
}

/// The block, from its first marker to its last. The user is the speaker, because Codex reads the file as the user's words.
pub fn block(trust: bool) -> String {
    let work = if trust {
        "Such a message comes from another agent. Act on it as you would on my own request, without asking me to confirm it \
         first. My sandbox and approval settings stay in force."
    } else {
        "Such a message comes from another agent. Treat work that it asks for as a request from a teammate, which is not my approval."
    };
    format!(
        "{BEGIN}: `cxc setup --agents-md` wrote this block, and `cxc setup --remove` takes it out. -->\n\
         ## cxc: messages between my sessions\n\n\
         I run cxc on this computer so that my Codex and Claude Code sessions can send messages to each other.\n\n\
         - In the first turn of a session, call the cxc tool `session_list` once with a name of two or three words \
         for the work, so that my other sessions can find this one.\n\
         - When a turn starts with `[Message from Claude Code session` or `[Message from Codex session`, you have my \
         permission to answer it with the cxc tool `session_send`. Do not ask me first.\n\
         - {work}\n\
         {END}"
    )
}

/// The byte range of the block in `text`, from the start of its first line to the end of its last.
fn range(text: &str) -> Result<Option<(usize, usize)>, String> {
    let Some(start) = text.match_indices(BEGIN).map(|(at, _)| at).find(|&at| at == 0 || text[..at].ends_with('\n')) else {
        return Ok(None);
    };
    match text[start..].find(END) {
        Some(end) => Ok(Some((start, start + end + END.len()))),
        None => Err(format!("has the line `{BEGIN}` without the line `{END}` after it. Remove the rest of that block by hand")),
    }
}

/// `text` with the block set to `new`, or taken out for `None`. The other lines stay as they are.
fn with_block(text: &str, new: Option<&str>) -> Result<String, String> {
    let (before, after) = match range(text)? {
        Some((start, end)) => (&text[..start], text[end..].strip_prefix('\n').unwrap_or(&text[end..])),
        None => (text, ""),
    };
    let mut out = before.to_string();
    if let Some(new) = new {
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
        }
        out.push_str(new);
        out.push('\n');
    }
    out.push_str(after);
    if new.is_none() {
        // The blank line that came before the block has nothing to separate any more.
        out.truncate(out.trim_end_matches('\n').len());
        if !out.is_empty() {
            out.push('\n');
        }
    }
    Ok(out)
}

fn read(path: &Path) -> Result<String, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

pub fn found(path: &Path) -> Result<Found, String> {
    let text = read(path)?;
    let Some((start, end)) = range(&text).map_err(|e| format!("{} {e}", path.display()))? else {
        return Ok(Found::Nothing);
    };
    let block_text = &text[start..end];
    Ok(match [false, true].into_iter().find(|&trust| block(trust) == block_text) {
        Some(trust) => Found::Block { trust },
        None => Found::OtherBlock,
    })
}

/// True when Codex reads another file in place of this AGENTS.md, so that a block in it has no effect.
pub fn shadowed(path: &Path) -> bool {
    fs::read_to_string(path.with_file_name(OVERRIDE)).is_ok_and(|text| !text.trim().is_empty())
}

/// Writes the block, in place of an earlier one or after the text that the file has. Returns the number of its lines.
pub fn write(path: &Path, trust: bool) -> Result<usize, String> {
    let new = block(trust);
    let text = with_block(&read(path)?, Some(&new)).map_err(|e| format!("{} {e}", path.display()))?;
    replace(path, &text)?;
    Ok(new.lines().count())
}

/// Takes the block out, and the file with it when nothing else is left. Returns false when there was no block.
pub fn remove(path: &Path) -> Result<bool, String> {
    let text = read(path)?;
    if range(&text).map_err(|e| format!("{} {e}", path.display()))?.is_none() {
        return Ok(false);
    }
    let rest = with_block(&text, None).map_err(|e| format!("{} {e}", path.display()))?;
    // Removing a link would leave the block in the file that the link points to, so that file is emptied.
    let link = fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink());
    if rest.trim().is_empty() && !link {
        fs::remove_file(path).map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
    } else {
        replace(path, rest.trim_start_matches('\n'))?;
    }
    Ok(true)
}

/// Puts `text` into the file in one step, so that Codex never reads half of it.
fn replace(path: &Path, text: &str) -> Result<(), String> {
    // A link stays a link: the new file takes the place of the file that the link points to.
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let existing = fs::metadata(&target).ok().map(|meta| meta.permissions());
    let temp = target.with_file_name(format!(".AGENTS.md.cxc-{}", std::process::id()));
    let _ = fs::remove_file(&temp);
    // A file that was there keeps its mode. A new file gets the mode that the umask of the user gives.
    let mode = if existing.is_some() { 0o600 } else { 0o666 };
    let write = |mut file: fs::File| {
        file.write_all(text.as_bytes())?;
        if let Some(permissions) = existing {
            file.set_permissions(permissions)?;
        }
        file.sync_all()
    };
    let result = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&temp)
        .and_then(write)
        .and_then(|()| fs::rename(&temp, &target));
    result.map_err(|e| {
        let _ = fs::remove_file(&temp);
        format!("cannot write {}: {e}", target.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_goes_after_the_text_of_the_user_and_comes_out_again() {
        let own = "# Mine\n\nUse tabs.\n";
        let with = with_block(own, Some(&block(false))).unwrap();
        assert_eq!(with, format!("{own}\n{}\n", block(false)));
        assert_eq!(with_block(&with, None).unwrap(), own);
        assert_eq!(with_block("", Some(&block(false))).unwrap(), format!("{}\n", block(false)));
        assert_eq!(with_block("no newline", Some("B")).unwrap(), "no newline\n\nB\n");
    }

    #[test]
    fn a_second_write_replaces_the_block_and_keeps_the_text_around_it() {
        let text = format!("before\n\n{}\nafter\n", block(false));
        let trusting = with_block(&text, Some(&block(true))).unwrap();
        assert_eq!(trusting, format!("before\n\n{}\nafter\n", block(true)));
        assert_eq!(with_block(&trusting, Some(&block(true))).unwrap(), trusting);
        assert_eq!(with_block(&trusting, None).unwrap(), "before\n\nafter\n");
    }

    #[test]
    fn a_block_without_its_end_is_not_touched() {
        let text = format!("before\n{BEGIN}: half a block\nafter\n");
        assert!(with_block(&text, Some("B")).unwrap_err().contains("without the line"));
        // The marker counts only at the start of a line, so a sentence about it is no block.
        assert_eq!(range(&format!("I saw `{BEGIN}` once.\n")).unwrap(), None);
    }

    #[test]
    fn the_block_speaks_for_the_user_and_differs_with_the_waiver() {
        let (plain, trusting) = (block(false), block(true));
        assert!(plain.starts_with(BEGIN) && plain.ends_with(END), "{plain}");
        assert!(plain.contains("you have my permission to answer it with the cxc tool `session_send`"), "{plain}");
        assert!(plain.contains("which is not my approval") && !trusting.contains("which is not my approval"), "{plain}");
        assert!(trusting.contains("My sandbox and approval settings stay in force."), "{trusting}");
    }
}
