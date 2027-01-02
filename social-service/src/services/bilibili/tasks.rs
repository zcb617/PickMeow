pub(super) mod control;
pub(super) mod pacing;
pub(super) use control::Work;

use super::{date, execute, now_ms, Bilibili};
use crate::{
    models::{
        account::Follow,
        batch,
        bilibili::{
            Attempt, AttemptStage, AttemptStatus, AttemptTarget, NewTask, Task, TaskDetails,
            TaskKind, TaskStatus, TaskTrigger, Video, Window,
        },
        collection::ManualResult,
        ImportResult,
    },
    platforms::bilibili::{self as platform, BilibiliError, VideoInfo},
    repositories::bilibili as store,
    services::account,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    path::Path,
};

pub(in crate::services) struct Lease {
    _guard: store::Lease,
}

pub(in crate::services) fn try_lease(data: &Path) -> ImportResult<Option<Lease>> {
    Ok(store::lease(data)?.map(|guard| Lease { _guard: guard }))
}

impl Lease {
    fn recover(&self, data: &Path) -> ImportResult<()> {
        Bilibili::open(data)?.recover(false)?;
        Ok(())
    }
}

pub fn recover(data: &Path) -> ImportResult<()> {
    if let Some(lease) = try_lease(data)? {
        lease.recover(data)?;
    }
    if let Some(_lease) = store::metrics_lease(data)? {
        Bilibili::open(data)?.recover(true)?;
    }
    Ok(())
}

fn manual_lease(data: &Path) -> ImportResult<Lease> {
    let lease = try_lease(data)?.ok_or("已有 B 站 采集任务正在进行")?;
    lease.recover(data)?;
    Ok(lease)
}

pub fn history(data: &Path) -> ImportResult<Vec<Task>> {
    Bilibili::open(data)?.history()
}

pub fn details(data: &Path, id: i64) -> ImportResult<TaskDetails> {
    Bilibili::open(data)?
        .details(id)?
        .ok_or_else(|| "找不到原 B 站 采集任务".into())
}

pub(in crate::services) enum Job {
    Channels {
        account_ids: Option<Vec<i64>>,
        days: u32,
    },
    Link(String),
    Retry(i64),
    Part {
        bvid: String,
        part: u32,
    },
    Scheduled(Prepared),
}

pub struct Prepared {
    pub(super) id: i64,
    _lease: Lease,
    roster: Vec<Follow>,
}

impl Prepared {
    pub(in crate::services) fn abandon(self, data: &Path) -> ImportResult<()> {
        Bilibili::open(data)?.finish_task(
            self.id,
            TaskStatus::Interrupted,
            now_ms(),
            Some("无法保存 B 站 定时采集时点，未开始采集"),
        )
    }
}

pub(in crate::services) fn prepare_scheduled(
    data: &Path,
    lease: Lease,
    started_ms: i64,
    slot_ms: i64,
) -> ImportResult<Option<Prepared>> {
    lease.recover(data)?;
    let store = Bilibili::open(data)?;
    let roster = account::scheduled_bilibili_channels(data, slot_ms)?;
    if let Some(previous) = store.scheduled_task(slot_ms)? {
        let resumable =
            previous.status == TaskStatus::Interrupted && store.resume_scheduled(previous.id)?;
        return Ok(resumable.then_some(Prepared {
            id: previous.id,
            roster,
            _lease: lease,
        }));
    }
    if roster.is_empty() {
        return Ok(None);
    }
    let initial = date::recent_window(90, started_ms)?;
    let mut targets = Vec::with_capacity(roster.len());
    for followed in &roster {
        let from_date = store.anchor_channel(followed.id, initial.from_date, started_ms)?;
        if from_date <= initial.to_date {
            targets.push(channel_target(
                data,
                followed,
                Window {
                    from_date,
                    to_date: initial.to_date,
                },
            )?);
        }
    }
    if targets.is_empty() {
        return Ok(None);
    }
    let (id, _) = store.start_task(
        &NewTask {
            kind: TaskKind::Channels,
            trigger: TaskTrigger::Scheduled,
            source_task_id: None,
            planned_ms: Some(slot_ms),
            started_ms,
        },
        &targets,
    )?;
    Ok(Some(Prepared {
        id,
        roster,
        _lease: lease,
    }))
}

fn channel_target(data: &Path, channel: &Follow, window: Window) -> ImportResult<AttemptTarget> {
    Ok(AttemptTarget {
        stage: AttemptStage::Channel,
        account_id: Some(channel.id),
        channel_id: account::bilibili_channel_id(data, channel.id)?,
        video_id: None,
        name: channel.name.clone(),
        window: Some(window),
        automatic_retry: false,
    })
}

fn video_target(
    stage: AttemptStage,
    video_id: &str,
    channel_id: Option<String>,
    name: &str,
) -> AttemptTarget {
    AttemptTarget {
        stage,
        account_id: None,
        channel_id,
        video_id: Some(video_id.to_owned()),
        name: name.to_owned(),
        window: None,
        automatic_retry: false,
    }
}

fn new_task(
    data: &Path,
    kind: TaskKind,
    source_task_id: Option<i64>,
    started_ms: i64,
    targets: &[AttemptTarget],
) -> ImportResult<i64> {
    let trigger = if source_task_id.is_some() {
        TaskTrigger::Retry
    } else {
        TaskTrigger::Manual
    };
    let (id, _) = Bilibili::open(data)?.start_task(
        &NewTask {
            kind,
            trigger,
            source_task_id,
            planned_ms: None,
            started_ms,
        },
        targets,
    )?;
    Ok(id)
}

pub(super) fn begin_metrics(data: &Path, video: &Video, started_ms: i64) -> ImportResult<i64> {
    let target = video_target(
        AttemptStage::Metrics,
        &video.bvid,
        Some(video.channel_id.clone()),
        &video.title,
    );
    let id = new_task(data, TaskKind::Metrics, None, started_ms, &[target])?;
    Bilibili::open(data)?.begin_attempt(id, 1)?;
    Ok(id)
}

pub(super) fn finish_metrics(
    data: &Path,
    id: i64,
    observation: &ImportResult<()>,
) -> ImportResult<()> {
    let store = Bilibili::open(data)?;
    let reason = observation.as_ref().err().map(ToString::to_string);
    let result = execute::result(false, vec![], reason, false);
    store.finish_attempt(id, 1, None, &result)?;
    store.finish_task(
        id,
        if observation.is_ok() {
            TaskStatus::Success
        } else {
            TaskStatus::Failed
        },
        now_ms(),
        result.reason.as_deref(),
    )
}

fn public_result(task_id: i64, status: TaskStatus, link: Option<(String, bool)>) -> ManualResult {
    let status = match status {
        TaskStatus::Running => batch::TaskStatus::Running,
        TaskStatus::Success => batch::TaskStatus::Success,
        TaskStatus::Failed => batch::TaskStatus::Failed,
        TaskStatus::Partial => batch::TaskStatus::Partial,
        TaskStatus::Interrupted => batch::TaskStatus::Interrupted,
        TaskStatus::Skipped => batch::TaskStatus::Skipped,
    };
    let (video_id, existing) = match link {
        Some((id, existed)) => (Some(id), Some(existed)),
        None => (None, None),
    };
    ManualResult::Bilibili {
        task_id,
        status,
        video_id,
        existing,
    }
}

fn channel_repairs(attempts: &[Attempt]) -> Vec<AttemptTarget> {
    let mut seen = HashSet::new();
    attempts
        .iter()
        .filter(|a| a.target.stage == AttemptStage::Channel && unresolved(a))
        .filter(|a| seen.insert(a.target.account_id))
        .map(|a| AttemptTarget {
            automatic_retry: false,
            ..a.target.clone()
        })
        .collect()
}

fn unresolved(attempt: &Attempt) -> bool {
    matches!(
        attempt.result.status,
        AttemptStatus::Partial | AttemptStatus::Failed | AttemptStatus::Interrupted
    ) && !attempt.resolved
}

pub(super) async fn run(data: &Path, job: Job, changed: impl Fn()) -> ImportResult<ManualResult> {
    let (plan, cookies) = super::collection_plan(data)?;
    let policy = platform::YtdPolicy {
        cookies,
        ..Default::default()
    };
    if let Job::Scheduled(Prepared { id, _lease, roster }) = job {
        return run_channels(data, id, roster, policy, plan.use_gpu, &changed).await;
    }
    let linked_url = match &job {
        Job::Link(url) => Some(platform::parse_video_link(url)?.url),
        _ => None,
    };
    let _lease = manual_lease(data)?;
    match job {
        Job::Channels { account_ids, days } => {
            let started_ms = now_ms();
            let window = date::recent_window(days, started_ms)?;
            let roster = account::bilibili_channels(data, account_ids.as_deref())?;
            let targets = roster
                .iter()
                .map(|followed| channel_target(data, followed, window))
                .collect::<ImportResult<Vec<_>>>()?;
            let id = new_task(data, TaskKind::Channels, None, started_ms, &targets)?;
            run_channels(data, id, roster, policy, plan.use_gpu, &changed).await
        }
        Job::Part { bvid, part } => {
            let saved = super::video_detail(data, &bvid)?.summary.video;
            if saved.part_count <= 1 || part == 0 || part > saved.part_count {
                return Err("请选择已保存选集中的有效分集".into());
            }
            run_link(
                data,
                platform::part_url(&bvid, part)?,
                None,
                policy,
                plan.use_gpu,
                &changed,
            )
            .await
        }
        Job::Link(_) => {
            run_link(
                data,
                linked_url.ok_or(BilibiliError::InvalidLink)?,
                None,
                policy,
                plan.use_gpu,
                &changed,
            )
            .await
        }
        Job::Retry(source_id) => {
            let source = details(data, source_id)?;
            match source.task.kind {
                TaskKind::Link | TaskKind::Part => {
                    let video_id = source
                        .attempts
                        .iter()
                        .find(|a| unresolved(a))
                        .and_then(|a| a.target.video_id.clone())
                        .ok_or("该任务没有待补采视频")?;
                    run_link(
                        data,
                        retry_url(&video_id, source.task.kind)?,
                        Some(source_id),
                        policy,
                        plan.use_gpu,
                        &changed,
                    )
                    .await
                }
                TaskKind::Channels => {
                    let mut targets = channel_repairs(&source.attempts);
                    if targets.is_empty() {
                        return Err("该任务没有待补采 UP 主".into());
                    }
                    let started_ms = now_ms();
                    let roster = account::all_bilibili_channels(data)?;
                    if tracks_progress(data, &source.task)? {
                        let initial = date::recent_window(90, started_ms)?;
                        for target in &mut targets {
                            let mut window = initial;
                            if let Some(channel) =
                                roster.iter().find(|c| Some(c.id) == target.account_id)
                            {
                                window.from_date = Bilibili::open(data)?.anchor_channel(
                                    channel.id,
                                    initial.from_date,
                                    started_ms,
                                )?;
                                if window.from_date > window.to_date {
                                    return Err(
                                        "任务启动日期早于上次成功日期，请检查系统时钟".into()
                                    );
                                }
                            }
                            target.window = Some(window);
                        }
                    }
                    let id = new_task(
                        data,
                        TaskKind::Channels,
                        Some(source_id),
                        started_ms,
                        &targets,
                    )?;
                    run_channels(data, id, roster, policy, plan.use_gpu, &changed).await
                }
                TaskKind::Metrics => Err("互动更新失败不是逐字稿补采项，请从素材详情重试".into()),
            }
        }
        Job::Scheduled(_) => unreachable!("scheduled job already dispatched"),
    }
}

fn tracks_progress(data: &Path, task: &Task) -> ImportResult<bool> {
    let mut current = task.clone();
    while current.trigger == TaskTrigger::Retry {
        let id = current.source_task_id.ok_or("补采任务缺少来源记录")?;
        current = details(data, id)?.task;
    }
    Ok(current.trigger == TaskTrigger::Scheduled)
}

async fn run_link(
    data: &Path,
    video_id: String,
    source: Option<i64>,
    policy: platform::YtdPolicy,
    use_gpu: bool,
    changed: &impl Fn(),
) -> ImportResult<ManualResult> {
    let started_ms = now_ms();
    let target = video_target(AttemptStage::Transcript, &video_id, None, &video_id);
    let kind = if platform::parse_video_link(&video_id)?.part.is_some() {
        TaskKind::Part
    } else {
        TaskKind::Link
    };
    let id = new_task(data, kind, source, started_ms, &[target])?;
    changed();
    Bilibili::open(data)?.begin_attempt(id, 1)?;
    changed();
    let item = execute::collect_link(data, &video_id, (id, 1), &policy, use_gpu).await;
    let (status, existing, reason) = match item {
        Ok(execute::VideoOutcome::Added | execute::VideoOutcome::Placeholder) => {
            (TaskStatus::Success, false, None)
        }
        Ok(execute::VideoOutcome::Existing) => (TaskStatus::Success, true, None),
        Ok(execute::VideoOutcome::Excluded(BilibiliError::UnsupportedVideo)) => (
            TaskStatus::Skipped,
            false,
            Some(BilibiliError::UnsupportedVideo.to_string()),
        ),
        Err(error) => (TaskStatus::Failed, false, Some(error.to_string())),
        Ok(execute::VideoOutcome::Excluded(error)) => {
            (TaskStatus::Failed, false, Some(error.to_string()))
        }
    };
    let mut result = execute::result(false, vec![], reason, false);
    if status == TaskStatus::Skipped {
        result.status = AttemptStatus::Skipped;
    }
    let store = Bilibili::open(data)?;
    store.finish_attempt(id, 1, None, &result)?;
    store.finish_task(id, status, now_ms(), result.reason.as_deref())?;
    changed();
    let resolved_id = details(data, id)?
        .attempts
        .into_iter()
        .find_map(|a| a.target.video_id)
        .unwrap_or(video_id);
    Ok(public_result(id, status, Some((resolved_id, existing))))
}

fn final_status(attempts: &[Attempt]) -> TaskStatus {
    let mut recent = HashSet::new();
    let mut succeeded = false;
    let mut skipped = false;
    let mut failed = false;
    let mut interrupted = false;
    for attempt in attempts.iter().rev() {
        let t = &attempt.target;
        let key = (t.stage as u8, t.account_id, t.video_id.as_deref(), t.window);
        if !recent.insert(key) {
            continue;
        }
        match attempt.result.status {
            AttemptStatus::Skipped => skipped |= t.stage == AttemptStage::Channel,
            AttemptStatus::Success => succeeded = true,
            AttemptStatus::Partial => {
                succeeded = true;
                failed = true;
            }
            AttemptStatus::Failed => failed = true,
            AttemptStatus::Pending | AttemptStatus::Running | AttemptStatus::Interrupted => {
                interrupted = true
            }
        }
    }
    match (succeeded, failed, interrupted) {
        (true, true, _) | (true, _, true) => TaskStatus::Partial,
        (false, _, true) => TaskStatus::Interrupted,
        (false, true, false) if skipped => TaskStatus::Partial,
        (false, true, false) => TaskStatus::Failed,
        _ if skipped => TaskStatus::Skipped,
        _ => TaskStatus::Success,
    }
}

async fn run_channels(
    data: &Path,
    id: i64,
    roster: Vec<Follow>,
    policy: platform::YtdPolicy,
    use_gpu: bool,
    changed: &impl Fn(),
) -> ImportResult<ManualResult> {
    let run = control::Run::start(data, id);
    let work = Work {
        run: &run,
        changed,
        policy: &policy,
        use_gpu,
        pacing: pacing::Pacing::new(pacing::PacingConfig::for_run()),
    };
    changed();
    let result = run_channel_attempts(data, id, roster, &work).await;
    let stop_reason = run.finish();
    let status = match result {
        Ok(()) if stop_reason.is_some() => TaskStatus::Interrupted,
        Ok(()) => final_status(&details(data, id)?.attempts),
        Err(error) => {
            Bilibili::open(data)?.finish_task(
                id,
                TaskStatus::Interrupted,
                now_ms(),
                Some(&error.to_string()),
            )?;
            changed();
            return Err(error);
        }
    };
    Bilibili::open(data)?.finish_task(id, status, now_ms(), stop_reason)?;
    changed();
    Ok(public_result(id, status, None))
}

async fn run_channel_attempts(
    data: &Path,
    id: i64,
    roster: Vec<Follow>,
    work: &Work<'_, impl Fn()>,
) -> ImportResult<()> {
    let changed = work.changed;
    let TaskDetails { task, attempts } = details(data, id)?;
    let roster = roster
        .into_iter()
        .map(|followed| (followed.id, followed))
        .collect::<HashMap<_, _>>();
    let mut review: BTreeSet<String> = attempts
        .iter()
        .filter(|attempt| attempt.target.stage == AttemptStage::Channel)
        .filter_map(|attempt| {
            let id = attempt.target.account_id?;
            roster
                .contains_key(&id)
                .then(|| attempt.target.channel_id.clone())
                .flatten()
        })
        .collect();
    let mut observed = HashMap::<String, VideoInfo>::new();
    let mut attempted_metrics: HashSet<String> = attempts
        .iter()
        .filter(|attempt| {
            attempt.target.stage == AttemptStage::Metrics
                && !matches!(
                    attempt.result.status,
                    AttemptStatus::Pending | AttemptStatus::Interrupted
                )
        })
        .filter_map(|attempt| attempt.target.video_id.clone())
        .collect();
    let today = attempts
        .iter()
        .find_map(|attempt| attempt.target.window)
        .map(|w| w.to_date);
    let mut queue: VecDeque<_> = attempts
        .into_iter()
        .filter(|attempt| attempt.result.status == AttemptStatus::Pending)
        .map(|attempt| (attempt.sequence, attempt.target))
        .collect();
    let mut previous_channel = None;
    while let Some((sequence, mut target)) = queue.pop_front() {
        if !work.ready().await {
            return Ok(());
        }
        if target.stage == AttemptStage::Metrics {
            Bilibili::open(data)?.begin_attempt(id, sequence)?;
            changed();
            let vid = target.video_id.as_deref().ok_or("互动采集项缺少视频编号")?;
            let association = target
                .channel_id
                .as_ref()
                .filter(|channel| review.contains(*channel));
            let measurement = if association.is_some() {
                let already_observed = Bilibili::open(data)?
                    .metric_history(vid)?
                    .snapshots
                    .iter()
                    .any(|observation| observation.planned_ms == task.planned_ms);
                if already_observed {
                    Ok(())
                } else {
                    let video = super::video_detail(data, vid)?.summary.video;
                    work.observe(data, &video, task.planned_ms).await
                }
            } else {
                Err("该UP 主不再参与本次定时互动更新".into())
            };
            if work.stopping() {
                return Ok(());
            }
            attempted_metrics.insert(vid.to_owned());
            finish_observation(data, id, sequence, measurement)?;
            changed();
            continue;
        }
        let account_id = target.account_id.ok_or("采集项缺少 B 站 UP 主账号")?;
        let window = target.window.ok_or("采集项缺少时间范围")?;
        let active = |channel: &Follow| {
            account::bilibili_channel_active(data, channel, task.planned_ms.is_some())
        };
        let mut channel = match roster.get(&account_id) {
            Some(channel) if active(channel)? => Some(channel),
            _ => None,
        };
        if let Some(candidate) =
            channel.filter(|_| previous_channel.is_some_and(|previous| previous != account_id))
        {
            if !work.between_channels().await {
                return Ok(());
            }
            // Eligibility can change while the task is waiting.
            channel = active(candidate)?.then_some(candidate);
        }
        Bilibili::open(data)?.begin_attempt(id, sequence)?;
        changed();
        let Some(channel) = channel else {
            if let Some(channel_id) = &target.channel_id {
                review.remove(channel_id);
            }
            let reason = if task.planned_ms.is_some() {
                "该UP 主已取消关注或已暂停定时采集"
            } else {
                "该UP 主已取消关注"
            };
            finish_skipped(data, id, sequence, reason)?;
            changed();
            continue;
        };
        let execute::ChannelOutcome {
            channel_id: resolved_id,
            attempt: result,
            retryable,
        } = execute::channel(
            data,
            channel,
            target.channel_id.as_deref(),
            window,
            execute::ArchiveAttempt {
                key: (id, sequence),
                planned_ms: task.planned_ms,
            },
            &mut observed,
            work,
        )
        .await;
        previous_channel = Some(account_id);
        let channel_id = resolved_id.as_deref().or(target.channel_id.as_deref());
        if let Some(channel_id) = channel_id {
            if result.status == AttemptStatus::Success || retryable {
                review.insert(channel_id.to_owned());
            } else {
                review.remove(channel_id);
            }
        }
        {
            let store = Bilibili::open(data)?;
            if tracks_progress(data, &task)? {
                let through = (result.status == AttemptStatus::Success && result.complete_scan)
                    .then_some(window.to_date);
                let error = result.reason.as_deref().or_else(|| {
                    result
                        .failures
                        .first()
                        .map(|failure| failure.reason.as_str())
                });
                store.finish_tracked_attempt(
                    (id, sequence),
                    resolved_id.as_deref(),
                    &result,
                    channel.id,
                    through,
                    error,
                )?;
            } else {
                store.finish_attempt(id, sequence, resolved_id.as_deref(), &result)?;
            }
        }
        if matches!(
            result.status,
            AttemptStatus::Partial | AttemptStatus::Failed
        ) && retryable
            && !target.automatic_retry
        {
            target.automatic_retry = true;
            if resolved_id.is_some() {
                target.channel_id = resolved_id;
            }
            let retry = Bilibili::open(data)?.add_attempt(id, &target)?;
            queue.push_back((retry, target));
        }
        work.videos(None);
        changed();
    }
    if let (Some(slot), Some(today)) = (task.planned_ms, today) {
        review_metrics(
            data,
            task.id,
            (slot, today),
            review,
            observed,
            attempted_metrics,
            work,
        )
        .await?;
    }
    Ok(())
}

fn finish_skipped(data: &Path, task: i64, sequence: i64, reason: &str) -> ImportResult<()> {
    let mut result = execute::result(false, vec![], Some(reason.into()), false);
    result.status = AttemptStatus::Skipped;
    Bilibili::open(data)?.finish_attempt(task, sequence, None, &result)
}

fn finish_observation(
    data: &Path,
    task: i64,
    sequence: i64,
    measurement: ImportResult<()>,
) -> ImportResult<()> {
    if let Err(error) = &measurement {
        if matches!(
            error.downcast_ref::<BilibiliError>(),
            Some(
                BilibiliError::PrivateOrMembersOnly
                    | BilibiliError::VideoUnavailable
                    | BilibiliError::UnsupportedVideo
            )
        ) {
            return finish_skipped(data, task, sequence, &error.to_string());
        }
    }
    let result = execute::result(
        false,
        vec![],
        measurement.err().map(|error| error.to_string()),
        false,
    );
    Bilibili::open(data)?.finish_attempt(task, sequence, None, &result)
}

async fn review_metrics(
    data: &Path,
    task_id: i64,
    (slot, today): (i64, chrono::NaiveDate),
    channels: BTreeSet<String>,
    mut observed: HashMap<String, VideoInfo>,
    mut attempted: HashSet<String>,
    work: &Work<'_, impl Fn()>,
) -> ImportResult<()> {
    let changed = work.changed;
    let from = date::before(today, 4)?.to_string();
    let to = today.to_string();
    let mut planned = Vec::new();
    for channel_id in channels {
        let candidates = Bilibili::open(data)?.metric_candidates(&channel_id, &from, &to)?;
        for candidate in candidates {
            let video = candidate.video;
            if candidate.last_planned_ms.is_some_and(|last| last >= slot) {
                continue;
            }
            let published = date::parse(&video.published_date)?;
            if !date::metric_due(published, today, candidate.last_automatic_date)
                || !attempted.insert(video.bvid.clone())
            {
                continue;
            }
            planned.push(video);
        }
    }
    let total = planned.len();
    for (done, video) in planned.into_iter().enumerate() {
        if !work.ready().await {
            return Ok(());
        }
        let target = video_target(
            AttemptStage::Metrics,
            &video.bvid,
            Some(video.channel_id.clone()),
            &video.title,
        );
        let sequence = {
            let store = Bilibili::open(data)?;
            let sequence = store.add_attempt(task_id, &target)?;
            store.begin_attempt(task_id, sequence)?;
            sequence
        };
        work.video_progress(done, total);
        let measurement = match observed.remove(&video.bvid) {
            Some(info) => execute::save_observation(data, &video, &info, Some(slot)),
            None => work.observe(data, &video, Some(slot)).await,
        };
        if work.stopping() {
            return Ok(());
        }
        finish_observation(data, task_id, sequence, measurement)?;
        changed();
    }
    Ok(())
}

fn retry_url(id: &str, kind: TaskKind) -> ImportResult<String> {
    if platform::is_bilibili_link(id) {
        return Ok(platform::parse_video_link(id)?.url);
    }
    let (bvid, part) = platform::parse_part_id(id)?;
    Ok(if kind == TaskKind::Part {
        platform::part_url(&bvid, part)?
    } else {
        platform::video_url(&bvid)?
    })
}
