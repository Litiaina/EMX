//! Ephemeral wake-ups only; never authorization, presence or replay authority.
use std::{collections::HashMap, sync::Mutex};
use tokio::sync::watch;
pub(super) struct Signals {
    public: watch::Sender<i64>,
    private: Mutex<HashMap<String, watch::Sender<i64>>>,
}
impl Signals {
    pub(super) fn new() -> Self {
        let (public, _) = watch::channel(0);
        Self {
            public,
            private: Mutex::new(HashMap::new()),
        }
    }
    pub(super) fn subscribe(&self, uid: &str) -> (watch::Receiver<i64>, watch::Receiver<i64>) {
        let mut private = self.private.lock().unwrap_or_else(|e| e.into_inner());
        private.retain(|_, s| s.receiver_count() > 0);
        let recipient = private
            .entry(uid.into())
            .or_insert_with(|| watch::channel(0).0)
            .subscribe();
        (self.public.subscribe(), recipient)
    }
    pub(super) fn force(&self) {
        self.public.send_replace(0);
    }
    pub(super) fn notify(&self, sequence: i64, public: bool, recipients: &[String]) {
        if public {
            self.public.send_replace(sequence);
        }
        let mut private = self.private.lock().unwrap_or_else(|e| e.into_inner());
        private.retain(|_, s| s.receiver_count() > 0);
        for uid in recipients {
            if let Some(sender) = private.get(uid) {
                sender.send_replace(sequence);
            }
        }
    }
}
