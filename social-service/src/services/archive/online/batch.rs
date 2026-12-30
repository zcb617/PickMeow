mod review;
use super::{author, browser, ImportResult};
use crate::{
    models::{
        archive::{AuthorReport, Interruption},
        batch::{Attempt, Control, Event, Outcome, Round, Summary, Trigger},
        browser::Settings,
    },
    repositories::archive::history as store,
    services::{account, archive::ScheduledRun},
};
use std::{collections::VecDeque, ops::RangeInclusive, path::Path, sync::Mutex, time::Duration};

enum Targets<'a> {
    Roster,
    Manual(Option<&'a [String]>, RangeInclusive<i64>),
    Retry(Option<i64>),
}

enum Discovery {
    Checkpoint,
    Scheduled(fn(&Path) -> ImportResult<Option<i64>>),
    Manual(RangeInclusive<i64>),
}

struct BrowserSession<'a> {
    settings: &'a Settings,
    permit: Option<browser::Use>,
    waited: bool,
}

// Keep this round's attempts, not every scan or article progress update.
#[derive(Default)]
struct Feed {
    history: Vec<Event>,
    post_error: Option<String>,
    posts_waiting: bool,
    youtube_error: Option<String>,
    observer: Option<Box<dyn Fn(Event) + Send>>,
}

impl Feed {
    fn publish(&mut self, event: Event) {
        if matches!(event, Event::Start { .. }) {
            self.history.clear();
        } else if matches!(event, Event::Review { .. }) {
            self.history.retain(|e| {
                !matches!(
                    e,
                    Event::Review { .. }
                        | Event::Working { .. }
                        | Event::Paused { .. }
                        | Event::BrowserWaiting { .. }
                )
            });
        } else if matches!(event, Event::ScheduleError { .. }) {
            self.history
                .retain(|e| !matches!(e, Event::ScheduleError { .. }));
        } else {
            self.history.retain(|e| {
                !matches!(
                    e,
                    Event::Working { .. } | Event::Paused { .. } | Event::BrowserWaiting { .. }
                )
            });
        }
        if let Some(send) = &self.observer {
            send(event.clone());
        }
        self.history.push(event);
    }
}

// The archive job slot serializes runs. The UI can attach after startup catch-up.
#[derive(Default)]
pub struct Batch {
    signal: Mutex<Control>,
    feed: Mutex<Feed>,
}

impl Batch {
    pub fn watch(&self, send: impl Fn(Event) + Send + 'static) {
        let mut feed = self.feed.lock().unwrap();
        if feed.posts_waiting {
            send(Event::PostsBrowserWaiting { waiting: true });
        }
        if let Some(error) = &feed.post_error {
            send(Event::PostsChanged {
                error: Some(error.clone()),
            });
        }
        if let Some(error) = &feed.youtube_error {
            send(Event::YoutubeChanged {
                error: Some(error.clone()),
            });
        }
        for event in &feed.history {
            send(event.clone());
        }
        feed.observer = Some(Box::new(send));
    }

    // Post progress is durable. Notify the observer without mutating article replay or control.
    pub fn posts_changed(&self, error: Option<String>) {
        let mut feed = self.feed.lock().unwrap();
        feed.post_error = error.clone();
        if let Some(send) = &feed.observer {
            send(Event::PostsChanged { error });
        }
    }

    pub(in crate::services) fn posts_progress(&self) {
        let feed = self.feed.lock().unwrap();
        if let Some(send) = &feed.observer {
            send(Event::PostsChanged {
                error: feed.post_error.clone(),
            });
        }
    }

    pub(in crate::services) fn posts_browser_waiting(&self, waiting: bool) {
        let mut feed = self.feed.lock().unwrap();
        feed.posts_waiting = waiting;
        if let Some(send) = &feed.observer {
            send(Event::PostsBrowserWaiting { waiting });
        }
    }

    pub fn youtube_changed(&self, error: Option<String>) {
        let mut feed = self.feed.lock().unwrap();
        feed.youtube_error = error.clone();
        if let Some(send) = &feed.observer {
            send(Event::YoutubeChanged { error });
        }
    }

    pub fn browser_waiting(&self, waiting: bool) {
        self.feed
            .lock()
            .unwrap()
            .publish(Event::BrowserWaiting { waiting });
    }

    pub fn schedule_error(&self, message: String) {
        self.feed
            .lock()
            .unwrap()
            .publish(Event::ScheduleError { message });
    }

    #[cfg(test)]
    pub async fn execute(
        &self,
        data: &Path,
        port: Option<&Path>,
        trigger: Trigger,
    ) -> ImportResult<()> {
        self.execute_from(data, port, trigger, None).await
    }

    pub async fn execute_from(
        &self,
        data: &Path,
        port: Option<&Path>,
        trigger: Trigger,
        source: Option<i64>,
    ) -> ImportResult<()> {
        if trigger == Trigger::Scheduled {
            return Err("定时采集须先领取执行时点".into());
        }
        let targets = if trigger == Trigger::Retry {
            Targets::Retry(source)
        } else if source.is_some() {
            return Err("只有重试可指定原任务".into());
        } else {
            Targets::Roster
        };
        self.dispatch(data, port, trigger, targets, None).await
    }

    pub(in crate::services) async fn execute_manual(
        &self,
        data: &Path,
        port: Option<&Path>,
        handles: Option<&[String]>,
        window: RangeInclusive<i64>,
    ) -> ImportResult<()> {
        self.dispatch(
            data,
            port,
            Trigger::Manual,
            Targets::Manual(handles, window),
            None,
        )
        .await
    }

    pub async fn scheduled(
        &self,
        data: &Path,
        port: Option<&Path>,
        run: ScheduledRun,
    ) -> ImportResult<()> {
        self.dispatch(data, port, Trigger::Scheduled, Targets::Roster, Some(run))
            .await
    }

    async fn dispatch(
        &self,
        data: &Path,
        port: Option<&Path>,
        trigger: Trigger,
        targets: Targets<'_>,
        scheduled: Option<ScheduledRun>,
    ) -> ImportResult<()> {
        let publish = |event| {
            self.feed.lock().unwrap().publish(event);
            true
        };
        let summary = self
            .run_from(data, port, trigger, targets, scheduled, publish)
            .await?;
        publish(Event::Finished { summary });
        Ok(())
    }

    pub fn control(&self, action: Control) {
        let mut signal = self.signal.lock().unwrap();
        if *signal != Control::Stop {
            *signal = action;
        }
    }

    fn signal(&self) -> Control {
        *self.signal.lock().unwrap()
    }

    async fn ready(
        &self,
        mut reason: Option<String>,
        session: &mut BrowserSession<'_>,
        notify: &impl Fn(Event) -> bool,
    ) -> ImportResult<bool> {
        if reason.is_some() {
            self.control(Control::Pause);
        }
        let mut resume = false;
        loop {
            if browser::exiting() {
                self.control(Control::Stop);
            }
            match self.signal() {
                Control::Stop => return Ok(false),
                Control::Pause => {
                    drop(session.permit.take());
                    resume = true;
                    if !notify(Event::Paused {
                        reason: reason
                            .take()
                            .unwrap_or_else(|| "已暂停，继续后从未完成的部分开始".into()),
                    }) {
                        self.control(Control::Stop);
                    }
                    while self.signal() == Control::Pause && !browser::exiting() {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
                Control::Continue => {
                    if session.permit.is_some() {
                        return Ok(true);
                    }
                    session.permit = browser::acquire(
                        session.settings,
                        || self.signal() == Control::Continue,
                        || {
                            session.waited = true;
                            resume = true;
                            let sent = notify(Event::BrowserWaiting { waiting: true });
                            if !sent {
                                self.control(Control::Stop);
                            }
                            sent
                        },
                    )
                    .await?;
                    if session.permit.is_some() && self.signal() == Control::Continue {
                        if resume && !notify(Event::BrowserWaiting { waiting: false }) {
                            self.control(Control::Stop);
                            return Ok(false);
                        }
                        return Ok(true);
                    }
                }
            }
        }
    }

    #[cfg(test)]
    pub async fn run(
        &self,
        data: &Path,
        port: Option<&Path>,
        trigger: Trigger,
        notify: impl Fn(Event) -> bool,
    ) -> ImportResult<Summary> {
        let targets = if trigger == Trigger::Retry {
            Targets::Retry(None)
        } else {
            Targets::Roster
        };
        self.run_from(data, port, trigger, targets, None, notify)
            .await
    }

    async fn run_from(
        &self,
        data: &Path,
        port: Option<&Path>,
        trigger: Trigger,
        targets: Targets<'_>,
        scheduled: Option<ScheduledRun>,
        notify: impl Fn(Event) -> bool,
    ) -> ImportResult<Summary> {
        let _lease = store::lease(data)?.ok_or("另一客户端正在采集")?;
        *self.signal.lock().unwrap() = Control::Continue;
        let started = match (&targets, &scheduled) {
            (_, Some(run)) => run.slot,
            (Targets::Manual(_, window), _) => *window.end(),
            _ => author::now_ms()?,
        };
        let handles = prepare_article_handles(data, &targets)?;
        let specified = matches!(targets, Targets::Manual(Some(_), _));
        let (settings, discovery) = match (scheduled, &targets) {
            (Some(run), _) => (run.settings, Discovery::Scheduled(run.latest_slot)),
            (None, Targets::Manual(_, window)) => {
                (browser::load(data)?, Discovery::Manual(window.clone()))
            }
            (None, _) => (browser::load(data)?, Discovery::Checkpoint),
        };
        let round = Round {
            trigger,
            started,
            browser: settings.active.clone(),
            handles,
            specified,
            source: match targets {
                Targets::Retry(source) => source,
                _ => None,
            },
            added: 0,
            outcomes: Default::default(),
        };
        self.run_articles(data, port, round, &settings, discovery, &notify)
            .await
    }

    async fn run_articles(
        &self,
        data: &Path,
        port: Option<&Path>,
        mut round: Round,
        settings: &Settings,
        discovery: Discovery,
        notify: &impl Fn(Event) -> bool,
    ) -> ImportResult<Summary> {
        let start = |round: &Round| {
            notify(Event::Start {
                trigger: round.trigger,
                specified: round.specified,
                handles: round.handles.clone(),
                to: round.started,
                browser: settings.active.clone(),
            })
        };
        let mut session = BrowserSession {
            settings,
            permit: None,
            waited: false,
        };
        let initial: ImportResult<bool> = async {
            if !start(&round) {
                return Err("无法发送采集进度，未启动任务".into());
            }
            let ready = self.ready(None, &mut session, notify).await?;
            // Only the initial browser wait may replace a scheduled slot, before any author starts.
            if ready && session.waited {
                if let Discovery::Scheduled(latest_slot) = discovery {
                    if let Some(slot) = latest_slot(data)? {
                        round.started = slot;
                        if !start(&round) {
                            return Err("无法发送采集进度，未启动任务".into());
                        }
                    }
                }
            }
            Ok(ready)
        }
        .await;
        let id = store::begin(data, &round)?;
        let (schedule, manual_window) = match discovery {
            Discovery::Scheduled(_) => (
                Some(crate::models::metrics::Schedule {
                    run: id,
                    slot: round.started,
                }),
                None,
            ),
            Discovery::Checkpoint => (None, None),
            Discovery::Manual(window) => (None, Some(window)),
        };
        let result: ImportResult<Summary> = async {
            let mut queue: VecDeque<_> = round.handles.iter().map(|h| (h.clone(), false)).collect();
            if !initial? {
                queue.clear();
            }
            let mut sequence = 0;
            let mut pause = None;
            while let Some((handle, retry)) = queue.pop_front() {
                if !self.ready(pause.take(), &mut session, notify).await? {
                    break;
                }
                let working = |progress| {
                    if !notify(Event::Working {
                        handle: handle.clone(),
                        retry,
                        progress,
                    }) {
                        self.control(Control::Stop);
                    }
                    self.signal() == Control::Continue
                };
                if !working(None) {
                    queue.push_front((handle, retry));
                    continue;
                }
                let mut shots = super::Shots::default();
                let result = author::sync_at(
                    data,
                    port,
                    &handle,
                    Some((settings, round.started, schedule)),
                    manual_window.clone(),
                    &mut shots,
                    |p| working(Some(p)),
                )
                .await;
                let (report, message, interruption) = unpack(result);
                let outcome = match interruption {
                    Some(Interruption::Skip(_)) => Outcome::Skipped,
                    Some(Interruption::Pause(reason)) => {
                        pause = Some(reason);
                        Outcome::Interrupted
                    }
                    None if message.is_none() => Outcome::Complete,
                    None if self.signal() != Control::Continue => Outcome::Interrupted,
                    None if retry => Outcome::Failed,
                    None => Outcome::Retry,
                };
                sequence += 1;
                round.added += report.as_ref().map_or(0, |r| r.added);
                round.outcomes.insert(handle.clone(), outcome);
                let attempt = Attempt {
                    sequence,
                    at: author::now_ms()?,
                    handle: handle.clone(),
                    retry,
                    outcome,
                    message: message.clone(),
                    report: report.clone(),
                    images: shots.names.len(),
                    image_labels: shots.labels,
                };
                store::append(data, id, &round, &attempt, &shots.names)?;
                if !notify(Event::Attempt {
                    handle: handle.clone(),
                    retry,
                    outcome,
                    message,
                    report: report.map(Box::new),
                }) {
                    self.control(Control::Stop);
                }
                match outcome {
                    Outcome::Interrupted => queue.push_front((handle, retry)),
                    Outcome::Retry => queue.push_back((handle, true)),
                    Outcome::Failed | Outcome::Skipped | Outcome::Complete => (),
                }
            }
            if let Some(plan) = schedule.filter(|_| self.signal() != Control::Stop) {
                self.review(data, port, &mut session, &round, plan, notify)
                    .await?;
            }
            let summary = Summary {
                stopped: self.signal() == Control::Stop,
                failed: round
                    .outcomes
                    .values()
                    .filter(|s| **s == Outcome::Failed)
                    .count(),
            };
            store::finish(
                data,
                id,
                if summary.stopped {
                    "stopped"
                } else {
                    "finished"
                },
                author::now_ms()?,
            )?;
            Ok(summary)
        }
        .await;
        if let Err(error) = &result {
            let _ = store::interrupt_open(data);
            notify(Event::Aborted {
                message: error.to_string(),
            });
        }
        result
    }
}

fn prepare_article_handles(data: &Path, targets: &Targets<'_>) -> ImportResult<Vec<String>> {
    store::interrupt_open(data)?;
    if let Targets::Manual(Some(handles), _) = targets {
        return account::require_collectable_handles(data, handles);
    }
    let mut handles: Vec<_> = account::accounts(data)?
        .into_iter()
        .map(|a| a.handle)
        .collect();
    let retry_only = matches!(targets, Targets::Retry(_));
    if let Targets::Retry(source) = targets {
        let previous = super::history::retry_handles(data, *source)?;
        handles.retain(|h| previous.contains(&h.to_ascii_lowercase()));
    }
    if handles.is_empty() {
        return Err(if retry_only {
            "没有仍启用采集的失败作者"
        } else {
            "请先在关注管理中启用 X 作者采集"
        }
        .into());
    }
    Ok(handles)
}

fn unpack(
    result: ImportResult<AuthorReport>,
) -> (Option<AuthorReport>, Option<String>, Option<Interruption>) {
    match result {
        Ok(mut report) => {
            let reason = report.interruption.take();
            let message = report.incomplete.clone();
            (Some(report), message, reason)
        }
        Err(error) => (
            None,
            Some(error.to_string()),
            error.downcast_ref::<Interruption>().cloned(),
        ),
    }
}
