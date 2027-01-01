use crate::models::ImportResult;
use std::{
    sync::{Condvar, LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::watch;

pub(crate) static JOBS: LazyLock<Jobs> = LazyLock::new(Jobs::default);
pub(super) const EXITING: &str = "客户端正在退出，本次 XBrowser 采集未完成";

pub(crate) struct Jobs {
    active: Mutex<usize>,
    finished: Condvar,
    exiting: watch::Sender<bool>,
}

impl Default for Jobs {
    fn default() -> Self {
        Self {
            active: Mutex::new(0),
            finished: Condvar::new(),
            exiting: watch::Sender::new(false),
        }
    }
}

impl Jobs {
    pub(in crate::platforms::x) fn begin(&self) -> ImportResult<Job<'_>> {
        let mut active = self.active.lock().unwrap();
        if *self.exiting.borrow() {
            return Err(EXITING.into());
        }
        *active += 1;
        Ok(Job(self))
    }

    pub(super) fn shutdown(&self, wait: Duration) -> bool {
        let active = self.active.lock().unwrap();
        self.exiting.send_replace(true);
        let (active, _) = self
            .finished
            .wait_timeout_while(active, wait, |n| *n != 0)
            .unwrap();
        *active == 0
    }
}

pub(in crate::platforms::x) struct Job<'a>(&'a Jobs);

impl Job<'_> {
    pub(in crate::platforms::x) fn exiting(&self) -> watch::Receiver<bool> {
        self.0.exiting.subscribe()
    }
}

impl Drop for Job<'_> {
    fn drop(&mut self) {
        let mut active = self.0.active.lock().unwrap();
        *active -= 1;
        if *active == 0 {
            self.0.finished.notify_all();
        }
    }
}
