//! Watches the volume-down key for as long as an agent works on the main screen.

use std::{
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
    thread,
    time::{Duration, Instant},
};

pub(crate) static VOLUME_STOP: VolumeStop = VolumeStop {
    stop: OnceLock::new(),
    until: Mutex::new(None),
};

pub(crate) struct VolumeStop {
    stop: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// None while no thread watches.
    until: Mutex<Option<Instant>>,
}

impl VolumeStop {
    pub(crate) fn install(&self, stop: impl Fn() + Send + Sync + 'static) {
        let _ = self.stop.set(Box::new(stop));
    }

    pub(crate) fn watch(&'static self, lifetime: Duration) {
        let watched = self.until().replace(Instant::now() + lifetime).is_some();
        if watched {
            return;
        }
        thread::spawn(|| {
            let mut wanted = true;
            let ended = runtime::watch_volume_down(
                || {
                    wanted = self.wanted();
                    wanted
                },
                || {
                    if let Some(stop) = self.stop.get() {
                        stop();
                    }
                },
            );
            if wanted {
                *self.until() = None;
                eprintln!("droidbridged: volume keys are not watched: {ended:?}");
            }
        });
    }

    pub(crate) fn end(&self) {
        if let Some(until) = &mut *self.until() {
            *until = Instant::now();
        }
    }

    fn wanted(&self) -> bool {
        let mut until = self.until();
        *until = until.filter(|until| Instant::now() < *until);
        until.is_some()
    }

    fn until(&self) -> MutexGuard<'_, Option<Instant>> {
        self.until.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
