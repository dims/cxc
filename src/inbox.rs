// SPDX-License-Identifier: Apache-2.0
//! What cxc has received from other sessions and has not yet handed to its Codex session.
//!
//! A message leaves by one of three ways. A `session_send` call that waits for a reply from
//! that session takes it. Otherwise the push thread takes it and starts a turn in Codex. If that fails,
//! the message stays here and goes out with the result of the next tool call.

use crate::mcp::Call;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// Enough to match a late report to its message, without growing for the life of a long session.
const MAX_SENT: usize = 64;

pub struct Message {
    pub from: String,
    pub from_name: Option<String>,
    pub text: String,
    /// The number of the connection that the message came in on. A lower number came first.
    pub order: u64,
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

/// Why a waiting send call woke up.
pub enum Event {
    Report(Report),
    Reply(Vec<Message>),
    TimedOut,
    Cancelled,
    /// The Codex session has ended.
    Closed,
}

struct Sent {
    msg_id: String,
    to: String,
    report: Option<Report>,
    /// True while the send call still runs, so reports go to that call.
    waiting: bool,
    /// The address whose messages the call takes as the reply, when it waits for one.
    reply_from: Option<String>,
}

#[derive(Default)]
struct State {
    unread: Vec<Item>,
    stuck: Vec<Item>,
    stuck_reason: String,
    sent: Vec<Sent>,
    closed: bool,
}

impl State {
    /// True when no running send call waits for this item, so the push thread may take it.
    fn free(&self, item: &Item) -> bool {
        match item {
            Item::Notice(_) => true,
            Item::Message(message) => {
                !self.sent.iter().any(|sent| sent.waiting && sent.reply_from.as_deref() == Some(&message.from))
            }
        }
    }
}

#[derive(Default)]
pub struct Inbox {
    state: Mutex<State>,
    changed: Condvar,
}

impl Inbox {
    pub fn add(&self, message: Message) {
        let mut state = self.state.lock().unwrap();
        // Keeps the messages in the order of their connections, whichever thread got here first.
        let later = |item: &Item| matches!(item, Item::Message(other) if other.order > message.order);
        let place = state.unread.iter().position(later).unwrap_or(state.unread.len());
        state.unread.insert(place, Item::Message(message));
        self.changed.notify_all();
    }

    /// Call before the message goes out, so that a fast report or reply finds the call.
    pub fn begin(&self, msg_id: &str, to: &str, reply_from: Option<&str>) {
        let mut state = self.state.lock().unwrap();
        if state.sent.len() >= MAX_SENT {
            let oldest_done = state.sent.iter().position(|sent| !sent.waiting).unwrap_or(0);
            state.sent.remove(oldest_done);
        }
        let reply_from = reply_from.map(str::to_string);
        state.sent.push(Sent { msg_id: msg_id.to_string(), to: to.to_string(), report: None, waiting: true, reply_from });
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

    /// Waits until the deadline for a report about `msg_id`, or for the reply if the call asked for one.
    pub fn wait(&self, msg_id: &str, deadline: Instant, call: &Call) -> Event {
        let mut state = self.state.lock().unwrap();
        loop {
            // First, so that a cancelled call does not take a reply that nobody would then read.
            if call.is_cancelled() {
                return Event::Cancelled;
            }
            if state.closed {
                return Event::Closed;
            }
            let Some(sent) = state.sent.iter_mut().find(|sent| sent.msg_id == msg_id) else { return Event::TimedOut };
            if let Some(report) = sent.report.take() {
                return Event::Report(report);
            }
            if let Some(from) = sent.reply_from.clone() {
                let is_reply = |item: &Item| matches!(item, Item::Message(message) if message.from == from);
                if state.unread.iter().any(is_reply) {
                    let (reply, rest): (Vec<Item>, Vec<Item>) = std::mem::take(&mut state.unread).into_iter().partition(is_reply);
                    state.unread = rest;
                    let messages = reply.into_iter().filter_map(|item| match item {
                        Item::Message(message) => Some(message),
                        Item::Notice(_) => None,
                    });
                    return Event::Reply(messages.collect());
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return Event::TimedOut;
            }
            state = self.changed.wait_timeout(state, deadline - now).unwrap().0;
        }
    }

    /// Gives back a reply that a send call took and could not return, because the call was cancelled.
    pub fn put_back(&self, messages: Vec<Message>) {
        self.state.lock().unwrap().unread.splice(0..0, messages.into_iter().map(Item::Message));
        self.changed.notify_all();
    }

    /// The send call is over. A later report becomes a notice, and a later reply starts a turn.
    pub fn finish(&self, msg_id: &str) {
        if let Some(sent) = self.state.lock().unwrap().sent.iter_mut().find(|sent| sent.msg_id == msg_id) {
            sent.waiting = false;
        }
        self.changed.notify_all();
    }

    /// For the push thread. Blocks until something is there that no send call waits for, gives other
    /// lines `delay` to arrive, and takes all of it. `None` once the inbox is closed.
    pub fn next_batch(&self, delay: Duration) -> Option<Vec<Item>> {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.closed {
                return None;
            }
            if state.unread.iter().any(|item| state.free(item)) {
                break;
            }
            state = self.changed.wait(state).unwrap();
        }
        drop(state);
        std::thread::sleep(delay);
        let mut state = self.state.lock().unwrap();
        let unread = std::mem::take(&mut state.unread);
        let (batch, rest): (Vec<Item>, Vec<Item>) = unread.into_iter().partition(|item| state.free(item));
        state.unread = rest;
        Some(batch)
    }

    /// The push thread could not start a turn for these. They go out with the next tool result.
    pub fn stick(&self, items: Vec<Item>, reason: String) {
        let mut state = self.state.lock().unwrap();
        state.stuck.extend(items);
        state.stuck_reason = reason;
    }

    /// The items that no turn could be started for, with the reason of the last failure.
    pub fn take_stuck(&self) -> Option<(String, Vec<Item>)> {
        let mut state = self.state.lock().unwrap();
        let stuck = std::mem::take(&mut state.stuck);
        (!stuck.is_empty()).then(|| (std::mem::take(&mut state.stuck_reason), stuck))
    }

    /// Wakes the waiting calls, so that a cancelled one sees its flag. Taking the lock first means
    /// that a call which has just looked at its flag is already waiting when the wake-up comes.
    pub fn wake(&self) {
        drop(self.state.lock().unwrap());
        self.changed.notify_all();
    }

    pub fn close(&self) {
        self.state.lock().unwrap().closed = true;
        self.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const A: &str = "uds:/s/a.sock";
    const B: &str = "uds:/s/b.sock";

    fn report(status: &str) -> Report {
        Report { status: status.into(), reason: Some("why".into()) }
    }

    fn message(from: &str, text: &str) -> Message {
        Message { from: from.into(), from_name: None, text: text.into(), order: 0 }
    }

    #[test]
    fn messages_are_kept_in_the_order_of_their_connections() {
        let inbox = Inbox::default();
        for (order, text) in [(2, "third"), (1, "first"), (1, "second"), (3, "fourth")] {
            inbox.add(Message { order, ..message(A, text) });
        }
        assert_eq!(texts(&inbox.next_batch_now()), ["first", "second", "third", "fourth"]);
    }

    fn cancelled() -> Call {
        let call = Call::default();
        call.cancel_for_test();
        call
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    fn texts(items: &[Item]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                Item::Message(message) => message.text.clone(),
                Item::Notice(text) => format!("notice: {text}"),
            })
            .collect()
    }

    #[test]
    fn a_report_reaches_the_waiting_send() {
        let inbox = Inbox::default();
        inbox.begin("m1", "\"frontend\"", None);
        inbox.report("m1", report("held"));
        assert!(matches!(inbox.wait("m1", soon(), &Call::default()), Event::Report(r) if r == report("held")));
        assert!(inbox.next_batch_now().is_empty());
    }

    #[test]
    fn a_wait_ends_at_the_deadline_and_when_cancelled() {
        let inbox = Inbox::default();
        inbox.begin("m1", "\"frontend\"", Some(A));
        let start = Instant::now();
        assert!(matches!(inbox.wait("m1", start + Duration::from_millis(50), &Call::default()), Event::TimedOut));
        assert!(start.elapsed() >= Duration::from_millis(50));
        assert!(matches!(inbox.wait("m1", start + Duration::from_secs(60), &cancelled()), Event::Cancelled));
    }

    #[test]
    fn a_wait_ends_when_the_session_ends() {
        let inbox = Arc::new(Inbox::default());
        inbox.begin("m1", "\"frontend\"", Some(A));
        let waiter = {
            let inbox = inbox.clone();
            std::thread::spawn(move || {
                matches!(inbox.wait("m1", Instant::now() + Duration::from_secs(60), &Call::default()), Event::Closed)
            })
        };
        std::thread::sleep(Duration::from_millis(50));
        let closed_at = Instant::now();
        inbox.close();
        assert!(waiter.join().unwrap());
        assert!(closed_at.elapsed() < Duration::from_secs(10));
        // A wait that starts after the end returns at once.
        assert!(matches!(inbox.wait("m1", Instant::now() + Duration::from_secs(60), &Call::default()), Event::Closed));
    }

    #[test]
    fn wake_ends_a_wait_that_was_cancelled_later() {
        let inbox = Arc::new(Inbox::default());
        let call = Arc::new(Call::default());
        inbox.begin("m1", "\"frontend\"", Some(A));
        let waiter = {
            let (inbox, call) = (inbox.clone(), call.clone());
            std::thread::spawn(move || {
                matches!(inbox.wait("m1", Instant::now() + Duration::from_secs(60), &call), Event::Cancelled)
            })
        };
        std::thread::sleep(Duration::from_millis(50));
        call.cancel_for_test();
        inbox.wake();
        assert!(waiter.join().unwrap());
    }

    #[test]
    fn a_cancelled_send_leaves_the_reply_for_a_turn() {
        let inbox = Inbox::default();
        inbox.begin("m1", "\"frontend\"", Some(A));
        inbox.add(message(A, "the reply"));
        assert!(matches!(inbox.wait("m1", soon(), &cancelled()), Event::Cancelled));
        inbox.finish("m1");
        assert_eq!(texts(&inbox.next_batch_now()), ["the reply"]);
    }

    #[test]
    fn a_reply_that_is_put_back_comes_before_newer_messages() {
        let inbox = Inbox::default();
        inbox.begin("m1", "\"frontend\"", Some(A));
        inbox.add(message(A, "the reply"));
        let Event::Reply(reply) = inbox.wait("m1", soon(), &Call::default()) else { panic!("expected the reply") };
        inbox.add(message(B, "newer"));
        inbox.put_back(reply);
        inbox.finish("m1");
        assert_eq!(texts(&inbox.next_batch_now()), ["the reply", "newer"]);
    }

    #[test]
    fn a_waiting_send_takes_the_reply_and_nothing_else() {
        let inbox = Inbox::default();
        inbox.begin("m1", "\"frontend\"", Some(A));
        inbox.add(message(B, "from another session"));
        inbox.add(message(A, "the reply"));
        inbox.add(message(A, "more of it"));
        let Event::Reply(reply) = inbox.wait("m1", soon(), &Call::default()) else { panic!("expected the reply") };
        assert_eq!(reply.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["the reply", "more of it"]);
        assert_eq!(texts(&inbox.next_batch_now()), ["from another session"]);
    }

    #[test]
    fn the_push_thread_leaves_a_reply_for_the_waiting_send() {
        let inbox = Inbox::default();
        inbox.begin("m1", "\"frontend\"", Some(A));
        inbox.add(message(A, "the reply"));
        inbox.add(message(B, "other"));
        assert_eq!(texts(&inbox.next_batch_now()), ["other"]);
        // Once the call is over, the reply is free for the push thread.
        inbox.finish("m1");
        assert_eq!(texts(&inbox.next_batch_now()), ["the reply"]);
    }

    #[test]
    fn a_send_that_does_not_wait_for_a_reply_leaves_messages_alone() {
        let inbox = Inbox::default();
        inbox.begin("m1", "\"frontend\"", None);
        inbox.add(message(A, "hello"));
        assert!(matches!(inbox.wait("m1", Instant::now(), &Call::default()), Event::TimedOut));
        assert_eq!(texts(&inbox.next_batch_now()), ["hello"]);
    }

    #[test]
    fn a_late_report_becomes_a_notice() {
        let inbox = Inbox::default();
        inbox.begin("m1", "\"frontend\"", None);
        inbox.finish("m1");
        inbox.report("m1", report("expired"));
        inbox.report("unknown", report("held"));
        assert_eq!(
            texts(&inbox.next_batch_now()),
            ["notice: Claude Code reported \"expired\" (why) for a message that this session sent to \"frontend\"."]
        );
    }

    #[test]
    fn stuck_items_come_out_once_with_the_reason() {
        let inbox = Inbox::default();
        assert!(inbox.take_stuck().is_none());
        inbox.add(message(A, "hello"));
        let batch = inbox.next_batch_now();
        inbox.stick(batch, "no codex".into());
        let (reason, stuck) = inbox.take_stuck().unwrap();
        assert_eq!((reason.as_str(), texts(&stuck)), ("no codex", vec!["hello".to_string()]));
        assert!(inbox.take_stuck().is_none());
    }

    #[test]
    fn next_batch_blocks_until_there_is_something_and_ends_when_closed() {
        let inbox = Arc::new(Inbox::default());
        let pusher = {
            let inbox = inbox.clone();
            std::thread::spawn(move || {
                let first = inbox.next_batch(Duration::from_millis(100)).map(|batch| texts(&batch));
                (first, inbox.next_batch(Duration::ZERO).is_none())
            })
        };
        std::thread::sleep(Duration::from_millis(30));
        inbox.add(message(A, "one"));
        // Arrives within the delay, so it is part of the same batch.
        inbox.add(message(A, "two"));
        std::thread::sleep(Duration::from_millis(300));
        inbox.close();
        assert_eq!(pusher.join().unwrap(), (Some(vec!["one".to_string(), "two".to_string()]), true));
    }

    #[test]
    fn the_list_of_sent_messages_stays_small_and_keeps_running_calls() {
        let inbox = Inbox::default();
        inbox.begin("running", "\"frontend\"", None);
        for n in 0..(MAX_SENT + 10) {
            inbox.begin(&format!("m{n}"), "\"frontend\"", None);
            inbox.finish(&format!("m{n}"));
        }
        assert_eq!(inbox.state.lock().unwrap().sent.len(), MAX_SENT);
        inbox.report("running", report("held"));
        assert!(matches!(inbox.wait("running", soon(), &Call::default()), Event::Report(_)));
        // The oldest finished call is forgotten, so a report about it is dropped.
        inbox.report("m0", report("held"));
        assert!(inbox.state.lock().unwrap().unread.is_empty());
    }

    impl Inbox {
        /// What the push thread would take right now, without blocking.
        fn next_batch_now(&self) -> Vec<Item> {
            let mut state = self.state.lock().unwrap();
            let unread = std::mem::take(&mut state.unread);
            let (batch, rest): (Vec<Item>, Vec<Item>) = unread.into_iter().partition(|item| state.free(item));
            state.unread = rest;
            batch
        }
    }
}
