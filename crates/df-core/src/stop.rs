//! The wait on a stop flag shared by the control plane's tasks.

use tokio::sync::watch;

/// Resolves when `stop` is set to `true` or its sender is dropped: a sender that is gone can never
/// set the flag again, so the task stops as well.
pub async fn stop_requested(stop: &mut watch::Receiver<bool>) {
    // An error means the sender is gone.
    stop.wait_for(|stop| *stop).await.ok();
}

#[cfg(test)]
mod tests {
    use futures::FutureExt as _;

    use super::*;

    #[tokio::test]
    async fn stays_pending_while_the_flag_is_false() {
        let (_sender, mut stop) = watch::channel(false);
        assert!(stop_requested(&mut stop).now_or_never().is_none());
    }

    #[tokio::test]
    async fn resolves_when_the_flag_is_set() {
        let (sender, mut stop) = watch::channel(false);
        sender.send_replace(true);
        assert!(stop_requested(&mut stop).now_or_never().is_some());
    }

    #[tokio::test]
    async fn resolves_when_the_sender_is_dropped() {
        let (sender, mut stop) = watch::channel(false);
        drop(sender);
        assert!(stop_requested(&mut stop).now_or_never().is_some());
    }
}
