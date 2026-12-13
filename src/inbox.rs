// SPDX-License-Identifier: Apache-2.0
//! What cxc has received from Claude Code and has not yet handed to Codex.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// Enough to match a late report to its message, without growing for the life of a long session.
const MAX_SENT: usize = 64;
/// A cancelled call has no way to wake a waiting thread directly, so waits look at the flag this often.
const CANCEL_CHECK: Duration = Duration::from_millis(250);

pub struct Message {
    pub from: String,
    pub from_name: Option<String>,
    pub text: String,
}

/// What Claude Code said about a message that cxc sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub status: String,
    pub reason: Option<String>,
}

pub enum Item {
    Message(Message),
    /// Text from cxc itself, for example a report that arrived after the send call had returned.
    Notice(String),
}

struct Sent {
    msg_id: String,
    to: String,
    report: Option<Report>,
    /// True while the send call still waits, so the report goes to that call.
    waiting: bool,
}

#[derive(Default)]
struct State {
    unread: Vec<Item>,
    sent: Vec<Sent>,
}

#[derive(Default)]
pub struct Inbox {
    state: Mutex<State>,
    changed: Condvar,
}

impl Inbox {
    pub fn add(&self, message: Message) {
        self.state.lock().unwrap().unread.push(Item::Message(message));
        self.changed.notify_all();
    }

    /// Everything received and not yet shown to Codex.
    pub fn take_unread(&self) -> Vec<Item> {
        std::mem::take(&mut self.state.lock().unwrap().unread)
    }

    /// Call before the message goes out, so that a fast report finds its message.
    pub fn sending(&self, msg_id: &str, to: &str) {
        let mut state = self.state.lock().unwrap();
        if state.sent.len() >= MAX_SENT {
            state.sent.remove(0);
        }
        state.sent.push(Sent { msg_id: msg_id.to_string(), to: to.to_string(), report: None, waiting: true });
    }

    /// A report from Claude Code about the message `msg_id`.
    pub fn report(&self, msg_id: &str, report: Report) {
        let mut state = self.state.lock().unwrap();
        let Some(sent) = state.sent.iter_mut().find(|sent| sent.msg_id == msg_id) else { return };
        if sent.waiting {
            sent.report = Some(report);
        } else {
            let reason = report.reason.map(|reason| format!(" ({reason})")).unwrap_or_default();
            let notice = format!(
                "Claude Code reported \"{}\"{reason} for a message that this session sent to {}.",
                report.status, sent.to
            );
            state.unread.push(Item::Notice(notice));
        }
        self.changed.notify_all();
    }

    /// Waits for a report about `msg_id` until the deadline. `None` means no report came, or the call was cancelled.
    pub fn wait_report(&self, msg_id: &str, deadline: Instant, cancelled: &AtomicBool) -> Option<Report> {
        let mut state = self.state.lock().unwrap();
        loop {
            let report = state.sent.iter_mut().find(|sent| sent.msg_id == msg_id).and_then(|sent| sent.report.take());
            let now = Instant::now();
            if report.is_some() || now >= deadline || cancelled.load(Ordering::SeqCst) {
                return report;
            }
            state = self.changed.wait_timeout(state, (deadline - now).min(CANCEL_CHECK)).unwrap().0;
        }
    }

    /// The send call is over. A later report about the message becomes a notice.
    pub fn sent(&self, msg_id: &str) {
        if let Some(sent) = self.state.lock().unwrap().sent.iter_mut().find(|sent| sent.msg_id == msg_id) {
            sent.waiting = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(status: &str) -> Report {
        Report { status: status.into(), reason: Some("why".into()) }
    }

    #[test]
    fn a_report_reaches_the_waiting_send() {
        let inbox = Inbox::default();
        inbox.sending("m1", "\"frontend\"");
        inbox.report("m1", report("held"));
        let got = inbox.wait_report("m1", Instant::now() + Duration::from_secs(5), &AtomicBool::new(false));
        assert_eq!(got, Some(report("held")));
        assert!(inbox.take_unread().is_empty());
    }

    #[test]
    fn no_report_means_none_after_the_deadline() {
        let inbox = Inbox::default();
        inbox.sending("m1", "\"frontend\"");
        let start = Instant::now();
        assert_eq!(inbox.wait_report("m1", start + Duration::from_millis(50), &AtomicBool::new(false)), None);
        assert!(start.elapsed() >= Duration::from_millis(50));
    }

    #[test]
    fn a_cancelled_wait_ends_early() {
        let inbox = Inbox::default();
        inbox.sending("m1", "\"frontend\"");
        let start = Instant::now();
        assert_eq!(inbox.wait_report("m1", start + Duration::from_secs(60), &AtomicBool::new(true)), None);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_late_report_becomes_a_notice() {
        let inbox = Inbox::default();
        inbox.sending("m1", "\"frontend\"");
        inbox.sent("m1");
        inbox.report("m1", report("expired"));
        inbox.report("unknown", report("held"));
        let unread = inbox.take_unread();
        assert_eq!(unread.len(), 1);
        let Item::Notice(text) = &unread[0] else { panic!("expected a notice") };
        assert_eq!(text, "Claude Code reported \"expired\" (why) for a message that this session sent to \"frontend\".");
    }

    #[test]
    fn the_list_of_sent_messages_stays_small() {
        let inbox = Inbox::default();
        for n in 0..(MAX_SENT + 10) {
            inbox.sending(&format!("m{n}"), "\"frontend\"");
        }
        assert_eq!(inbox.state.lock().unwrap().sent.len(), MAX_SENT);
        inbox.report("m0", report("held"));
        assert_eq!(inbox.wait_report("m0", Instant::now(), &AtomicBool::new(false)), None);
    }
}
