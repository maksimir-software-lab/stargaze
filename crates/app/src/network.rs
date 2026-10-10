//! Whether the app may use the network, set once at launch by `--offline`.

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, bail};

static IS_OFFLINE: AtomicBool = AtomicBool::new(false);

pub fn set_offline(is_offline: bool) {
    IS_OFFLINE.store(is_offline, Ordering::Relaxed);
}

pub fn is_offline() -> bool {
    IS_OFFLINE.load(Ordering::Relaxed)
}

/// Fails when downloads are switched off, so callers fall back to their caches.
pub fn ensure_online(url: &str) -> Result<()> {
    if is_offline() {
        bail!("offline; not requesting {url}");
    }

    Ok(())
}
