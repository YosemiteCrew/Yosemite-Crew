//! Desktop network and timer events are handled in order by one sync worker.
use crate::queue::{Change, Queue};
use std::io;
use std::time::Duration;
use yc_shared::sync::{Connection, DaemonStatus};

pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq)]
pub enum Delivery {
    Accepted,
    Rejected(Option<String>),
    Failed(String),
}

pub struct Daemon {
    queue: Queue,
    running: bool,
    online: bool,
}

impl Daemon {
    pub fn new(queue: Queue, online: bool) -> Self {
        Self {
            queue,
            running: false,
            online,
        }
    }

    /// The caller registers a timer only on the first transition to running.
    pub fn start(&mut self) -> bool {
        !std::mem::replace(&mut self.running, true)
    }

    pub fn stop(&mut self) {
        self.running = false;
    }

    pub fn status(&self) -> io::Result<DaemonStatus> {
        Ok(DaemonStatus {
            running: self.running,
            online: if self.online {
                Connection::Online
            } else {
                Connection::Offline
            },
            pending_count: self.queue.all()?.len() as i64,
        })
    }

    pub fn connection_changed(
        &mut self,
        online: bool,
        send: impl FnMut(&Change) -> Delivery,
    ) -> io::Result<Vec<(String, Delivery)>> {
        self.online = online;
        self.tick(online, send)
    }

    /// A tick takes a snapshot first. Changes queued while sending wait until the next tick.
    pub fn tick(
        &mut self,
        is_online: bool,
        mut send: impl FnMut(&Change) -> Delivery,
    ) -> io::Result<Vec<(String, Delivery)>> {
        let mut outcomes = Vec::new();
        if !self.running || !is_online {
            return Ok(outcomes);
        }
        for entry in self.queue.peek(None)? {
            let result = send(&entry.change);
            if result == Delivery::Accepted {
                self.queue.pop(&entry.id)?;
            } else {
                self.queue.mark_failed(&entry.id)?;
            }
            outcomes.push((entry.id, result));
        }
        Ok(outcomes)
    }
}
