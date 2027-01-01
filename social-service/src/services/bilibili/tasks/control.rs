use super::pacing::Pacing;
use crate::{
    models::{
        batch::Control,
        bilibili::{RunPhase, RunState, VideoProgress, USER_STOP_REASON},
        ImportResult,
    },
    platforms::bilibili::{self as platform, BilibiliError, RequestEnd, RequestHooks},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};
use tokio::{
    sync::watch,
    time::{sleep_until, Instant},
};

// The existing B 站 lease owns execution. This registry only addresses a live
// channel run in this process; a stale command cannot affect a later run.
type ActiveRuns = HashMap<PathBuf, (i64, watch::Sender<RunState>)>;
static RUNS: LazyLock<Mutex<ActiveRuns>> = LazyLock::new(Default::default);

pub(super) struct Run<'a> {
    data: &'a Path,
    id: i64,
    signal: watch::Sender<RunState>,
    exiting: watch::Receiver<bool>,
}

impl<'a> Run<'a> {
    pub(super) fn start(data: &'a Path, id: i64) -> Self {
        Self::with_exit_signal(data, id, platform::ytd_exit_signal())
    }

    fn with_exit_signal(data: &'a Path, id: i64, exiting: watch::Receiver<bool>) -> Self {
        let (signal, _) = watch::channel(RunState {
            cooldown_until_ms: None,
            phase: RunPhase::Running,
            restricted: false,
            restriction: None,
            videos: None,
        });
        RUNS.lock()
            .unwrap()
            .insert(data.to_owned(), (id, signal.clone()));
        Self {
            data,
            id,
            signal,
            exiting,
        }
    }

    fn stop_reason(&self) -> Option<&'static str> {
        if self.signal.borrow().phase == RunPhase::Stopping {
            Some(USER_STOP_REASON)
        } else if *self.exiting.borrow() {
            Some("应用已退出，本轮采集已中断")
        } else {
            None
        }
    }

    // Retire the target atomically with reading the final control; a command
    // acknowledged before retirement must not be lost at the end of a run.
    pub(super) fn finish(self) -> Option<&'static str> {
        let mut runs = RUNS.lock().unwrap();
        runs.remove(self.data);
        let reason = self.stop_reason();
        drop(runs);
        reason
    }
}

impl Drop for Run<'_> {
    fn drop(&mut self) {
        let mut runs = RUNS.lock().unwrap();
        if runs.get(self.data).is_some_and(|(id, _)| *id == self.id) {
            runs.remove(self.data);
        }
    }
}

pub fn state(data: &Path, id: i64) -> Option<RunState> {
    current_state(data, Some(id))
}

/// Omitted task ID addresses the current channel run in this data root.
pub fn current_state(data: &Path, id: Option<i64>) -> Option<RunState> {
    let runs = RUNS.lock().unwrap();
    let (_, signal) = runs
        .get(data)
        .filter(|(active, _)| id.is_none_or(|id| *active == id))?;
    let state = *signal.borrow();
    Some(state)
}

pub fn control(data: &Path, id: i64, action: Control) -> ImportResult<()> {
    let runs = RUNS.lock().unwrap();
    let (_, signal) = runs
        .get(data)
        .filter(|(active, _)| *active == id)
        .ok_or("该 B 站 频道采集任务未在运行")?;
    if signal.borrow().phase == RunPhase::Stopping && action != Control::Stop {
        return Err("该 B 站 频道采集任务正在终止".into());
    }
    signal.send_if_modified(|state| {
        let phase = match action {
            Control::Pause if state.phase == RunPhase::Paused => RunPhase::Paused,
            Control::Pause => RunPhase::Pausing,
            Control::Continue if state.phase == RunPhase::Cooldown => RunPhase::Cooldown,
            Control::Continue => RunPhase::Running,
            Control::Stop => RunPhase::Stopping,
        };
        let changed = state.phase != phase;
        state.phase = phase;
        if phase != RunPhase::Paused {
            state.restricted = false;
        }
        changed
    });
    Ok(())
}

pub(in crate::services::bilibili) struct Work<'a, F> {
    pub(super) run: &'a Run<'a>,
    pub(super) changed: &'a F,
    pub(in crate::services::bilibili) policy: &'a platform::YtdPolicy,
    pub(in crate::services::bilibili) use_gpu: bool,
    pub(super) pacing: Pacing,
}

impl<F: Fn()> Work<'_, F> {
    pub(in crate::services::bilibili) fn requests(
        &self,
    ) -> RequestHooks<
        impl AsyncFn() -> bool + '_,
        impl AsyncFn(RequestEnd) -> Result<bool, BilibiliError> + '_,
    > {
        RequestHooks {
            before: async || self.wait(self.pacing.request_deadline(), false).await,
            finished: async |end| self.request_finished(end).await,
        }
    }

    async fn request_finished(&self, end: RequestEnd) -> Result<bool, BilibiliError> {
        self.pacing.finished(end.at, end.error.is_none());
        let Some(BilibiliError::AccessRestricted(reason)) = end.error else {
            return Ok(false);
        };
        self.run
            .signal
            .send_modify(|state| state.restriction = Some(reason));
        let delay = self.pacing.next_cooling();
        let event = crate::models::bilibili::RestrictionEvent {
            at_ms: super::now_ms(),
            reason,
            paused: delay.is_none(),
        };
        if super::Bilibili::open(self.run.data)
            .and_then(|store| store.record_restriction(self.run.id, &event))
            .is_err()
        {
            eprintln!("B 站 任务 #{} 未能保存访问限制记录", self.run.id);
        }
        let retry = if let Some(delay) = delay {
            self.wait(Some(end.at + delay), true).await
        } else {
            if self.run.signal.send_if_modified(|state| {
                if state.phase == RunPhase::Stopping {
                    return false;
                }
                state.phase = RunPhase::Paused;
                state.restricted = true;
                true
            }) {
                (self.changed)();
            }
            if !self.ready().await {
                return Err(BilibiliError::Cancelled);
            }
            self.pacing.resumed();
            true
        };
        self.run.signal.send_modify(|state| {
            state.restriction = None;
            state.cooldown_until_ms = None;
        });
        retry.then_some(true).ok_or(BilibiliError::Cancelled)
    }

    pub(super) async fn between_channels(&self) -> bool {
        self.wait(Some(self.pacing.channel_deadline()), false).await
    }

    pub(in crate::services::bilibili) async fn ready(&self) -> bool {
        self.wait(None, false).await
    }

    // The timer runs against an absolute deadline, also while manually paused.
    // A resume therefore neither restarts the timer nor bypasses the remaining cooldown.
    async fn wait(&self, deadline: Option<Instant>, cooling: bool) -> bool {
        if cooling {
            let until = deadline.map(|deadline| {
                super::now_ms()
                    + deadline
                        .saturating_duration_since(Instant::now())
                        .as_millis() as i64
            });
            self.run
                .signal
                .send_modify(|state| state.cooldown_until_ms = until);
        }
        let mut signal = self.run.signal.subscribe();
        let mut exiting = self.run.exiting.clone();
        loop {
            if *exiting.borrow() {
                return false;
            }
            let phase = signal.borrow_and_update().phase;
            let deadline = match phase {
                RunPhase::Stopping => return false,
                RunPhase::Pausing => {
                    self.update_phase(RunPhase::Pausing, RunPhase::Paused);
                    continue;
                }
                // A pause never holds a ytd process or a database transaction.
                RunPhase::Paused => None,
                RunPhase::Running | RunPhase::Cooldown => {
                    let pending = deadline.filter(|t| *t > Instant::now());
                    let next = if pending.is_some() && cooling {
                        RunPhase::Cooldown
                    } else {
                        RunPhase::Running
                    };
                    if phase != next {
                        self.update_phase(phase, next);
                        continue;
                    }
                    if pending.is_none() {
                        return true;
                    }
                    pending
                }
            };
            tokio::select! {
                _ = exiting.wait_for(|exiting| *exiting) => return false,
                changed = signal.changed() => if changed.is_err() { return false; },
                _ = async { match deadline {
                    Some(t) => sleep_until(t).await,
                    None => std::future::pending::<()>().await,
                }} => (),
            }
        }
    }

    fn update_phase(&self, from: RunPhase, to: RunPhase) {
        if self.run.signal.send_if_modified(|state| {
            if state.phase != from {
                return false;
            }
            state.phase = to;
            true
        }) {
            (self.changed)();
        }
    }

    pub(in crate::services::bilibili) fn stop_reason(&self) -> Option<&'static str> {
        self.run.stop_reason()
    }

    pub(in crate::services::bilibili) fn stopping(&self) -> bool {
        self.stop_reason().is_some()
    }

    pub(in crate::services::bilibili) fn scan_progress(&self, found: usize) {
        self.videos(
            u32::try_from(found)
                .ok()
                .map(|found| VideoProgress::Scan { found }),
        );
    }

    pub(in crate::services::bilibili) fn video_progress(&self, done: usize, total: usize) {
        self.videos(
            u32::try_from(total)
                .ok()
                .zip(u32::try_from(done).ok())
                .map(|(total, done)| VideoProgress::Process { done, total }),
        );
    }

    pub(in crate::services::bilibili) fn videos(&self, videos: Option<VideoProgress>) {
        if self.run.signal.send_if_modified(|state| {
            let changed = state.videos != videos;
            state.videos = videos;
            changed
        }) {
            (self.changed)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::pacing::{Delay, PacingConfig};
    use super::*;
    use std::{
        cell::Cell,
        future::{poll_fn, Future},
        pin::Pin,
        task::Poll,
        time::Duration,
    };

    const LONG: Duration = Duration::from_secs(60);
    const LONG_DELAY: Delay = Delay(LONG, LONG);
    const LONG_COOLDOWNS: &[Delay] = &[LONG_DELAY; 3];

    async fn is_pending(mut future: Pin<&mut impl Future>) -> bool {
        poll_fn(|cx| Poll::Ready(future.as_mut().poll(cx).is_pending())).await
    }

    #[tokio::test]
    async fn checkpoint_waits_for_continue_and_stop_while_paused() -> ImportResult<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let run = Run::start(root, 1);
        let policy = crate::platforms::bilibili::YtdPolicy::default();
        let work = Work {
            run: &run,
            changed: &|| {},
            use_gpu: false,
            policy: &policy,
            pacing: Pacing::new(PacingConfig::for_run()),
        };
        for (action, ready) in [(Control::Continue, true), (Control::Stop, false)] {
            control(root, 1, Control::Pause)?;
            let mut checkpoint = std::pin::pin!(work.ready());
            assert!(poll_fn(|cx| Poll::Ready(checkpoint.as_mut().poll(cx).is_pending())).await);
            assert_eq!(state(root, 1).unwrap().phase, RunPhase::Paused);
            control(root, 1, action)?;
            assert_eq!(checkpoint.await, ready);
        }
        assert_eq!(run.finish(), Some(USER_STOP_REASON));
        let next = Run::start(root, 2);
        assert_eq!(current_state(root, None), state(root, 2));
        assert_eq!(current_state(root, Some(1)), None);
        assert_eq!(current_state(&root.join("another-root"), None), None);
        assert!(control(root, 1, Control::Stop).is_err());
        assert_eq!(state(root, 2).unwrap().phase, RunPhase::Running);
        assert_eq!(next.finish(), None);
        assert_eq!(current_state(root, None), None);
        Ok(())
    }

    #[tokio::test]
    async fn requests_wait_only_if_remote_gap_has_not_already_elapsed() -> ImportResult<()> {
        let dir = tempfile::tempdir()?;
        let run = Run::start(dir.path(), 1);
        let work = Work {
            run: &run,
            changed: &|| {},
            use_gpu: false,
            policy: &platform::YtdPolicy::default(),
            pacing: Pacing::new(PacingConfig {
                request: LONG_DELAY,
                ..PacingConfig::for_run()
            }),
        };
        let hooks = work.requests();
        let calls = Cell::new(0);
        let invoke = async || {
            calls.set(calls.get() + 1);
            Ok(())
        };
        // The first call has no wait. Simulate its audio download followed by a long local transcription.
        hooks
            .request(invoke, |_| Some(Instant::now() - LONG))
            .await?;
        hooks.request(invoke, |_| None).await?;
        assert_eq!(calls.get(), 2);
        let mut next = std::pin::pin!(hooks.request(invoke, |_| None));
        assert!(is_pending(next.as_mut()).await);
        control(dir.path(), 1, Control::Pause)?;
        assert!(is_pending(next.as_mut()).await);
        assert_eq!(state(dir.path(), 1).unwrap().phase, RunPhase::Paused);
        assert_eq!(calls.get(), 2);
        control(dir.path(), 1, Control::Stop)?;
        assert_eq!(next.await, Err(BilibiliError::Cancelled));
        assert_eq!(calls.get(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn channel_gap_is_distinct_and_reacts_to_application_exit_while_paused(
    ) -> ImportResult<()> {
        let dir = tempfile::tempdir()?;
        let (exit, signal) = watch::channel(false);
        let run = Run::with_exit_signal(dir.path(), 1, signal);
        let work = Work {
            run: &run,
            changed: &|| {},
            use_gpu: false,
            policy: &platform::YtdPolicy::default(),
            pacing: Pacing::new(PacingConfig {
                channel: LONG_DELAY,
                ..PacingConfig::for_run()
            }),
        };
        assert!(work.ready().await);
        let mut next = std::pin::pin!(work.between_channels());
        assert!(is_pending(next.as_mut()).await);
        control(dir.path(), 1, Control::Pause)?;
        assert!(is_pending(next.as_mut()).await);
        assert_eq!(state(dir.path(), 1).unwrap().phase, RunPhase::Paused);
        control(dir.path(), 1, Control::Continue)?;
        assert!(is_pending(next.as_mut()).await);
        control(dir.path(), 1, Control::Pause)?;
        assert!(is_pending(next.as_mut()).await);
        exit.send_replace(true);
        assert!(!next.await);
        assert!(work.stopping());
        Ok(())
    }

    #[tokio::test]
    async fn cooldown_preserves_deadline_through_pause_and_can_be_stopped() -> ImportResult<()> {
        let dir = tempfile::tempdir()?;
        let run = Run::start(dir.path(), 1);
        let work = Work {
            run: &run,
            changed: &|| {},
            use_gpu: false,
            policy: &platform::YtdPolicy::default(),
            pacing: Pacing::new(PacingConfig {
                cooling: LONG_COOLDOWNS,
                ..PacingConfig::for_run()
            }),
        };
        let hooks = work.requests();
        let calls = Cell::new(0);
        let mut request = std::pin::pin!(hooks.request(
            async || {
                calls.set(calls.get() + 1);
                Err::<(), _>(BilibiliError::AccessRestricted(
                    crate::models::bilibili::Restriction::Http429,
                ))
            },
            |_| None
        ));
        assert!(is_pending(request.as_mut()).await);
        assert_eq!(state(dir.path(), 1).unwrap().phase, RunPhase::Cooldown);
        assert_eq!(calls.get(), 1);
        let until = state(dir.path(), 1).unwrap().cooldown_until_ms.unwrap();
        assert!(until > super::super::now_ms());
        control(dir.path(), 1, Control::Continue)?;
        assert_eq!(state(dir.path(), 1).unwrap().phase, RunPhase::Cooldown);
        control(dir.path(), 1, Control::Pause)?;
        assert!(is_pending(request.as_mut()).await);
        let paused = state(dir.path(), 1).unwrap();
        assert_eq!(paused.phase, RunPhase::Paused);
        assert_eq!(paused.cooldown_until_ms, Some(until));
        assert!(!paused.restricted);
        assert_eq!(
            paused.restriction,
            Some(crate::models::bilibili::Restriction::Http429)
        );
        control(dir.path(), 1, Control::Continue)?;
        assert!(is_pending(request.as_mut()).await);
        assert_eq!(state(dir.path(), 1).unwrap().phase, RunPhase::Cooldown);
        control(dir.path(), 1, Control::Stop)?;
        assert_eq!(request.await, Err(BilibiliError::Cancelled));
        assert_eq!(calls.get(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn restriction_budget_resets_after_success_and_after_manual_continue() -> ImportResult<()>
    {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let run = Run::start(root, 1);
        let calls = Cell::new(0);
        let paused_after = Cell::new(Vec::new());
        let work = Work {
            run: &run,
            changed: &|| {
                let state = state(root, 1).unwrap();
                if state.phase == RunPhase::Paused {
                    assert!(state.restricted);
                    assert_eq!(
                        state.restriction,
                        Some(crate::models::bilibili::Restriction::LoginRequired)
                    );
                    let mut seen = paused_after.take();
                    seen.push(calls.get());
                    paused_after.set(seen);
                    control(root, 1, Control::Continue).unwrap();
                }
            },
            use_gpu: false,
            policy: &platform::YtdPolicy::default(),
            pacing: Pacing::new(PacingConfig::for_run()),
        };
        let hooks = work.requests();
        let invoke = async || {
            calls.set(calls.get() + 1);
            match calls.get() {
                2 | 11 => Ok(()),
                _ => Err(BilibiliError::AccessRestricted(
                    crate::models::bilibili::Restriction::LoginRequired,
                )),
            }
        };
        // Call 1 recovers automatically. Calls 3–6 exhaust the budget, followed by another
        // full budget at calls 7–10 after manual continuation. No other requests are retried.
        hooks.request(invoke, |_| None).await?;
        assert_eq!(calls.get(), 2);
        assert!(paused_after.take().is_empty());
        hooks.request(invoke, |_| None).await?;
        assert_eq!(paused_after.take(), [6, 10]);
        assert_eq!(calls.get(), 11);
        assert_eq!(state(root, 1).unwrap().restriction, None);
        assert_eq!(
            hooks
                .request(async || Err::<(), _>(BilibiliError::TimedOut), |_| None)
                .await,
            Err(BilibiliError::TimedOut)
        );
        Ok(())
    }
}
