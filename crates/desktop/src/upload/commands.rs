use super::{DesktopSync, UploadSession};
use serde::Serialize;
use yc_shared::sync::{DaemonStatus, State, StatusInput, Summary, SyncResult};

pub enum SyncHost<'a, C, S> {
    Starting { endpoint_configured: bool },
    Ready(&'a mut DesktopSync<C, S>),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReply<'a> {
    pub ok: bool,
    pub status: Summary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_results: Option<&'a [SyncResult]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub results: Option<&'a [SyncResult]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl<'a, C: FnMut() -> i64, S: UploadSession> SyncHost<'a, C, S> {
    /// Run on the store's worker. Only the channel name comes from the window.
    pub fn dispatch(
        self,
        channel: &str,
        network_online: bool,
        daemon_status: Option<DaemonStatus>,
    ) -> Result<Option<SyncReply<'a>>, String> {
        let manual = match channel {
            "yc:get-sync-status" => false,
            "yc:sync-now" => true,
            _ => return Ok(None),
        };
        let mut input = StatusInput {
            engine_ready: false,
            endpoint_configured: false,
            daemon_status,
            dirty_counts: Default::default(),
            last_sync_timestamps: Default::default(),
            last_error: None,
        };
        let (history, unavailable): (&[SyncResult], _) = match self {
            Self::Starting {
                endpoint_configured,
            } => {
                input.endpoint_configured = endpoint_configured;
                (&[], Some("sync-not-ready"))
            }
            Self::Ready(sync) => {
                if manual && network_online {
                    sync.last_manual = sync.sync();
                }
                input.engine_ready = true;
                input.endpoint_configured = sync.engine.transport.upload.endpoint.is_some();
                input
                    .dirty_counts
                    .insert("mutations".into(), sync.pending()?);
                if let Some(at) = sync.last_attempt {
                    input.last_sync_timestamps.insert("mutations".into(), at);
                }
                let errors = sync
                    .last_manual
                    .iter()
                    .flat_map(|r| &r.errors)
                    .map(String::as_str)
                    .collect::<Vec<_>>();
                if !errors.is_empty() {
                    input.last_error = Some(errors.join("; "));
                }
                (
                    sync.last_manual.as_slice(),
                    (!network_online).then_some("offline"),
                )
            }
        };
        let status = input.summarize();
        let error = if manual {
            unavailable
                .map(String::from)
                .or_else(|| status.last_error.clone())
        } else {
            None
        };
        Ok(Some(SyncReply {
            ok: error.is_none(),
            status,
            last_results: (!manual).then_some(history),
            results: (manual && unavailable.is_none()).then_some(history),
            error,
        }))
    }
}

impl SyncReply<'_> {
    pub fn settings_label(&self) -> String {
        let pending = self.status.pending_mutations;
        let label = match self.status.state {
            State::Idle => "Up to date",
            State::Pending => "Pending local changes",
            State::Offline => "Offline",
            State::Error => "Last sync failed",
            State::Blocked => "Waiting for sync endpoint",
            State::NotReady => "Starting up",
        };
        if pending <= 0 {
            return label.into();
        }
        let noun = if pending == 1 { "change" } else { "changes" };
        let phrase = format!("{pending} {noun} waiting to sync");
        if matches!(self.status.state, State::Idle | State::Pending) {
            phrase
        } else {
            format!("{label} · {phrase}")
        }
    }
}
