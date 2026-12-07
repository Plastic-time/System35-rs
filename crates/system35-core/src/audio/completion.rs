//! The single effect header's flags and queued WOM_OPEN/CLOSE/DONE messages.
//! Returning a buffer and dispatching its message are separate operations.

use super::Error;
use std::collections::VecDeque;

/// A host safety bound, not the original window queue's limit.
pub const MAX_PENDING_MESSAGES: u32 = 65_536;
pub const MAX_PENDING_DONE: u32 = MAX_PENDING_MESSAGES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Notification {
    Opened,
    Closed,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoneAction {
    Ignore,
    TryWrite,
    ResetClose,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectCompletionState {
    active: bool,
    infinite: bool,
    remaining: u32,
    in_queue: bool,
    ready: bool,
    pending_done: u32,
    messages: VecDeque<Notification>,
}

impl Default for EffectCompletionState {
    fn default() -> Self {
        Self {
            active: false,
            infinite: false,
            remaining: 1,
            in_queue: false,
            ready: true,
            pending_done: 0,
            messages: VecDeque::new(),
        }
    }
}

impl EffectCompletionState {
    /// Configure the current voice without discarding earlier window messages.
    /// The caller returns or resets a preceding physical buffer first.
    pub fn start(&mut self, repeats: u16) {
        self.active = true;
        self.infinite = repeats == 0;
        self.remaining = u32::from(repeats);
        self.ready = false;
    }

    /// Post WOM_OPEN (0x3BB). The original window procedure ignores it, but
    /// it still occupies one ordinary message dispatch.
    pub fn enqueue_opened(&mut self) -> Result<(), Error> {
        self.enqueue(Notification::Opened)
    }

    /// Post WOM_CLOSE (0x3BC) after a successful physical close. Posting does
    /// not change logical active or readiness; dispatching the message does.
    pub fn enqueue_closed(&mut self) -> Result<(), Error> {
        self.enqueue(Notification::Closed)
    }

    /// After a successful load, native SP waits with a CLOSE-only filter.
    /// Preserve every OPEN/DONE and the order of the other queued messages.
    /// The caller decides how to handle a device that has not posted CLOSE yet.
    pub fn prepare(&mut self) -> bool {
        if !self.ready
            && let Some(index) = self
                .messages
                .iter()
                .position(|message| *message == Notification::Closed)
        {
            self.messages.remove(index);
            self.ready = true;
        }
        self.ready
    }

    fn enqueue(&mut self, message: Notification) -> Result<(), Error> {
        if self.messages.len() as u32 == MAX_PENDING_MESSAGES {
            return Err(Error::Limit {
                resource: "pending effect messages",
                actual: self.messages.len() as u64 + 1,
                maximum: u64::from(MAX_PENDING_MESSAGES),
            });
        }
        self.messages.try_reserve(1).map_err(Error::Allocation)?;
        self.messages.push_back(message);
        Ok(())
    }

    /// A successful write owns one buffer. A failed write leaves any current
    /// buffer and the already-decremented repeat count unchanged.
    pub fn write_result(&mut self, accepted: bool) {
        if accepted {
            self.in_queue = true;
        }
    }

    /// Return the current buffer once; do not run its window callback here.
    pub fn returned(&mut self) -> Result<bool, Error> {
        if !self.in_queue {
            return Ok(false);
        }
        self.enqueue(Notification::Done)?;
        self.in_queue = false;
        self.pending_done += 1;
        Ok(true)
    }

    pub fn reset(&mut self) -> Result<bool, Error> {
        self.returned()
    }

    /// `0x413F7D` acts on current globals, ignoring the message's old handle
    /// and header. One dispatch consumes at most one queued message.
    pub fn dispatch_one(&mut self) -> DoneAction {
        match self.messages.pop_front() {
            None => return DoneAction::Ignore,
            Some(Notification::Opened) => return DoneAction::Ignore,
            Some(Notification::Closed) => {
                self.ready = true;
                return DoneAction::Ignore;
            }
            Some(Notification::Done) => {}
        }
        self.pending_done -= 1;
        if !self.active {
            return DoneAction::Ignore;
        }
        if self.infinite {
            return DoneAction::TryWrite;
        }
        self.remaining = self.remaining.wrapping_sub(1);
        if self.remaining == 0 {
            self.active = false;
            DoneAction::ResetClose
        } else {
            DoneAction::TryWrite
        }
    }

    /// Closing a device does not erase messages already posted to its window.
    pub fn close(&mut self) {
        self.active = false;
    }
    pub fn logical_active(&self) -> bool {
        self.active
    }
    pub fn header_in_queue(&self) -> bool {
        self.in_queue
    }
    pub fn infinite(&self) -> bool {
        self.infinite
    }
    pub fn remaining(&self) -> u32 {
        self.remaining
    }
    pub fn pending_done(&self) -> u32 {
        self.pending_done
    }
    pub fn pending_messages(&self) -> u32 {
        self.messages.len() as u32
    }
    pub fn ready(&self) -> bool {
        self.ready
    }
}
