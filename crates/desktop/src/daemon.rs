//! Desktop network and timer events are handled in order by one sync worker.
use crate::queue::{Change, Queue};
use std::io;
use std::time::Duration;
use yc_shared::sync::{Connection, DaemonStatus};

pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq)]
pub enum Delivery {
    Accepted(String),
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
        send: impl FnMut(&str, &Change) -> Delivery,
    ) -> io::Result<Vec<(String, Delivery)>> {
        self.online = online;
        self.tick(online, send)
    }

    /// A tick takes a snapshot first. Changes queued while sending wait until the next tick.
    pub fn tick(
        &mut self,
        is_online: bool,
        mut send: impl FnMut(&str, &Change) -> Delivery,
    ) -> io::Result<Vec<(String, Delivery)>> {
        if !self.running || !is_online {
            return Ok(Vec::new());
        }
        self.checked_batch(&mut |entry| Ok(send(&entry.id, &entry.change)))
    }

    pub(crate) fn network(&mut self, online: bool) {
        self.online = online;
    }

    pub(crate) fn checked_batch(
        &self,
        send: &mut dyn FnMut(&crate::queue::Mutation) -> io::Result<Delivery>,
    ) -> io::Result<Vec<(String, Delivery)>> {
        let (_delivery, batch) = self.queue.begin_delivery()?;
        let mut outcomes = Vec::with_capacity(batch.len());
        for entry in batch {
            if !outcomes.is_empty() && !self.queue.all()?.contains(&entry) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Pending batch changed",
                ));
            }
            let result = send(&entry)?;
            let accepted = match &result {
                Delivery::Accepted(id) if id != &entry.id => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Unexpected change identifier",
                    ));
                }
                Delivery::Accepted(_) => true,
                _ => false,
            };
            self.queue.finish_delivery(&entry, accepted)?;
            outcomes.push((entry.id, result));
        }
        Ok(outcomes)
    }
}
