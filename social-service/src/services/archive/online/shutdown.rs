//! A desktop exit cancels staged X article work; batch pause/stop is unchanged.
use crate::models::ImportResult;
use std::{
    sync::{Condvar, LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::watch;

pub(super) static ARTICLE_JOBS: LazyLock<ArticleJobs> = LazyLock::new(ArticleJobs::default);
const EXIT_WAIT: Duration = Duration::from_secs(5);
const EXITING: &str = "客户端正在退出，本次长文任务未完成";

pub(super) struct ArticleJobs {
    exiting: watch::Sender<bool>,
    active: Mutex<usize>,
    finished: Condvar,
}

impl Default for ArticleJobs {
    fn default() -> Self {
        Self {
            exiting: watch::Sender::new(false),
            active: Mutex::new(0),
            finished: Condvar::new(),
        }
    }
}

impl ArticleJobs {
    pub(super) fn begin(&self) -> ImportResult<ArticleJob<'_>> {
        let mut active = self.active.lock().unwrap();
        if *self.exiting.borrow() {
            return Err(EXITING.into());
        }
        *active += 1;
        Ok(ArticleJob(self))
    }

    fn shutdown(&self, wait: Duration) -> bool {
        let active = self.active.lock().unwrap();
        self.exiting.send_replace(true);
        let (active, _) = self
            .finished
            .wait_timeout_while(active, wait, |active| *active != 0)
            .unwrap();
        *active == 0
    }
}

pub(super) struct ArticleJob<'a>(&'a ArticleJobs);

impl ArticleJob<'_> {
    pub(super) fn exiting(&self) -> watch::Receiver<bool> {
        self.0.exiting.subscribe()
    }
}

impl Drop for ArticleJob<'_> {
    fn drop(&mut self) {
        let mut active = self.0.active.lock().unwrap();
        *active -= 1;
        if *active == 0 {
            self.0.finished.notify_all();
        }
    }
}

pub fn shutdown_x_article_jobs() -> bool {
    ARTICLE_JOBS.shutdown(EXIT_WAIT)
}
