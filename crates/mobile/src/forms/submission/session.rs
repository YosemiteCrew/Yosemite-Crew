//! Refresh a mobile session once before preparing a form submission.
use super::{Account, Host, Result, check};

const MISSING: &str = "Missing access token. Please sign in again.";
const EXPIRED: &str = "Your session expired. Please sign in again.";

pub struct Stored<T> {
    pub handle: T,
    pub expires_at_ms: Option<i64>,
}

/// Each handle is opaque, stable for one credential, and bound to the
/// supplied account and epoch. Never include the credential in the form.
pub trait Session: Host {
    type Handle: Eq;

    fn stored(&self, account: &Account, pending: bool) -> Option<Stored<Self::Handle>>;
    fn renew(&self, account: &Account) -> Option<Stored<Self::Handle>>;
    /// Save only if the account and previous handle are still current.
    fn replace(&self, account: &Account, old: &Self::Handle, new: &Stored<Self::Handle>) -> bool;
}

fn expired(deadline: Option<i64>, host: &impl Session) -> bool {
    deadline.is_some_and(|ms| ms != 0 && ms <= host.now().unix_ms().saturating_add(120_000))
}

pub(super) fn prepare<H: Session>(host: &H, account: &Account, pending: bool) -> Result<H::Handle> {
    let mut stored = host.stored(account, pending).ok_or(MISSING)?;
    check(host, account)?;
    let stale = expired(stored.expires_at_ms, host);
    if stale || matches!(stored.expires_at_ms, None | Some(0)) {
        check(host, account)?;
        let next = host.renew(account).ok_or(MISSING)?;
        check(host, account)?;
        if (stale && stored.handle == next.handle) || expired(next.expires_at_ms, host) {
            return Err(MISSING);
        }
        if stored.handle != next.handle {
            check(host, account)?;
            if !host.replace(account, &stored.handle, &next) {
                return Err(MISSING);
            }
            stored = next;
        }
    }
    if expired(stored.expires_at_ms, host) {
        return Err(EXPIRED);
    }
    Ok(stored.handle)
}
