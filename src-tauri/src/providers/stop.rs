//! Cooperative cancellation for active model streams. Dropping the active HTTP stream closes
//! its response connection; Ollama treats that as a cancellation request.

use std::sync::{atomic::{AtomicBool, Ordering}, OnceLock};
use tokio::sync::watch;

static STOP: OnceLock<watch::Sender<bool>> = OnceLock::new();
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

fn sender() -> &'static watch::Sender<bool> {
    STOP.get_or_init(|| {
        let (tx, _rx) = watch::channel(false);
        tx
    })
}

/// Request cancellation and wake a stream even when it is waiting for the next network chunk.
pub fn request() {
    STOP_REQUESTED.store(true, Ordering::SeqCst);
    sender().send_replace(true);
}

/// Retained for synchronous pipeline checkpoints.
pub fn requested() -> bool {
    STOP_REQUESTED.load(Ordering::SeqCst)
}

/// Resolves as soon as Stop is pressed, including while an HTTP read is pending.
pub async fn cancelled() {
    let mut rx = sender().subscribe();
    if *rx.borrow() { return; }
    let _ = rx.changed().await;
}

/// Clear the cancellation state at the start/end of a generation.
pub fn clear() {
    STOP_REQUESTED.store(false, Ordering::SeqCst);
    sender().send_replace(false);
}
