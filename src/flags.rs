//! Process-wide runtime flags (set once by the CLI at startup).

use std::sync::atomic::{AtomicBool, Ordering};

static FORCE: AtomicBool = AtomicBool::new(false);

/// `tatu apply --force`: skip the running-app guard on guarded providers.
pub fn set_force(v: bool) {
    FORCE.store(v, Ordering::Relaxed);
}

pub fn force() -> bool {
    FORCE.load(Ordering::Relaxed)
}
