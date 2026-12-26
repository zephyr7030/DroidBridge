//! Notifications on their way from the host's listener to the Automation scheduler. They live in
//! memory only.

use contract::ScalarValue;
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::{Mutex, mpsc};

const WAITING: usize = 64;

/// A notification an app just showed, or changed so that it alerts again.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationPosted {
    pub package_name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
}

impl NotificationPosted {
    pub(crate) fn facts(self) -> BTreeMap<String, ScalarValue> {
        [
            ("package_name", Some(self.package_name)),
            ("title", self.title),
            ("text", self.text),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key.to_owned(), ScalarValue::String(value?))))
        .collect()
    }
}

#[derive(Clone)]
pub struct NotificationEvents {
    own_package: Arc<str>,
    wanted: Arc<AtomicBool>,
    sender: mpsc::Sender<NotificationPosted>,
    receiver: Arc<Mutex<mpsc::Receiver<NotificationPosted>>>,
}

impl NotificationEvents {
    /// `own_package` shows what Automations send. One that ran for those would start itself.
    pub fn new(own_package: &str) -> Self {
        let (sender, receiver) = mpsc::channel(WAITING);
        Self {
            own_package: Arc::from(own_package),
            wanted: Arc::default(),
            sender,
            receiver: Arc::new(Mutex::new(receiver)),
        }
    }

    pub(crate) fn is_own(&self, package: &str) -> bool {
        *self.own_package == *package
    }

    /// Whether an enabled Automation waits for a notification. A host that must ask for them asks
    /// only then.
    pub fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Acquire)
    }

    pub(crate) fn want(&self, wanted: bool) {
        self.wanted.store(wanted, Ordering::Release);
    }

    /// Hands one over, unless it is DroidBridge's own, none is wanted or the scheduler is this far
    /// behind.
    pub fn publish(&self, posted: NotificationPosted) {
        if self.wanted() && !self.is_own(&posted.package_name) {
            let _ = self.sender.try_send(posted);
        }
    }

    pub(crate) async fn next(&self) -> NotificationPosted {
        match self.receiver.lock().await.recv().await {
            Some(posted) => posted,
            None => std::future::pending().await,
        }
    }
}
