use super::{author, browser, require_collectable, x, ImportResult, Path, Settings};
use crate::{
    models::{
        archive::Snapshot,
        metrics::{Candidate, Failure, History, Observation},
    },
    repositories::archive::{
        history::lease,
        metrics::{self as store, ResultEntry},
    },
};
use serde_json::Value;

const DAY: i64 = 86_400_000;
fn due(published: i64, started: i64, slot: i64, last: Option<i64>) -> bool {
    let age = started.saturating_sub(published);
    (0..=4 * DAY).contains(&age)
        && last
            .is_none_or(|prev| slot > prev && (age < 2 * DAY || slot.saturating_sub(prev) >= DAY))
}

pub(super) fn queue(
    data: &Path,
    handles: &[String],
    started: i64,
    slot: i64,
) -> ImportResult<Vec<Candidate>> {
    Ok(store::candidates(data, None, Some(started - 4 * DAY))?
        .into_iter()
        .filter(|a| {
            handles
                .iter()
                .any(|h| h.eq_ignore_ascii_case(a.handle.trim_start_matches('@')))
                && a.published
                    .is_some_and(|p| due(p, started, slot, a.last_slot))
        })
        .collect())
}

// Preserve abbreviated labels as labels, never multiply them into invented exact counts.
fn values(s: &Snapshot) -> [Option<String>; 5] {
    let raw: Value = serde_json::from_str(&s.raw).unwrap_or_default();
    let keys = ["浏览", "点赞", "收藏", "回复", "转帖"];
    std::array::from_fn(|i| {
        if let Some(exact) = s.values[i] {
            return Some(exact.to_string());
        }
        let label = raw[keys[i]].as_str()?.trim();
        let number = label
            .strip_suffix(['K', 'k', 'm', 'M', 'b', 'B', '万', '萬', '亿', '億'])?
            .trim();
        let n = number.replace(',', "").parse::<f64>().ok()?;
        (n.is_finite() && n >= 0.0).then(|| label.to_owned())
    })
}

pub(super) fn parse(time: String, raw: &Value) -> ImportResult<Option<Snapshot>> {
    let s = store::snapshot(time, raw)?;
    Ok(values(&s).iter().any(Option::is_some).then_some(s))
}

fn present(snapshots: Vec<Snapshot>) -> History {
    let mut latest: [Option<(String, i64)>; 5] = Default::default();
    let mut rows = vec![];
    for s in snapshots {
        let values = values(&s);
        if values.iter().all(Option::is_none) {
            continue;
        }
        for (dest, v) in latest.iter_mut().zip(&values) {
            if let Some(label) = v {
                dest.get_or_insert_with(|| (label.clone(), s.ms));
            }
        }
        rows.push(Observation { at: s.ms, values });
    }
    History { rows, latest }
}

pub fn history(data: &Path, id: &str) -> ImportResult<History> {
    Ok(present(store::history(data, id)?))
}

pub(super) async fn observe(
    data: &Path,
    port: Option<&Path>,
    settings: &Settings,
    a: &Candidate,
) -> ImportResult<Snapshot> {
    require_collectable(data, a.handle.trim_start_matches('@'))?;
    observe_article(port, settings, a).await
}

async fn observe_article(
    port: Option<&Path>,
    settings: &Settings,
    a: &Candidate,
) -> ImportResult<Snapshot> {
    let (id, handle) = x::parse_target(&a.url)?;
    if id != a.id || !handle.eq_ignore_ascii_case(a.handle.trim_start_matches('@')) {
        return Err("原帖链接与本地文章或作者不一致，已保留互动记录，请检查原帖".into());
    }
    let (time, raw) =
        x::article::observe(settings.clone(), port, &handle, &x::post_url(&handle, &id)).await?;
    parse(time, &raw)?.ok_or_else(|| "未读到有效的互动数据，已有记录不变，请稍后重试".into())
}

pub(super) fn failure(a: &Candidate, message: String) -> ImportResult<Failure> {
    Ok(Failure {
        id: a.id.clone(),
        title: a.title.clone(),
        at: author::now_ms()?,
        message,
    })
}

pub async fn sync_one(
    data: &Path,
    port: Option<&Path>,
    id: &str,
    waiting: impl Fn(bool) -> bool,
) -> ImportResult<History> {
    let _lease = lease(data)?.ok_or("另一客户端正在采集")?;
    let a = store::candidates(data, Some(id), None)?
        .pop()
        .ok_or("文章不存在")?;
    let result = match browser::load(data) {
        Ok(settings) => {
            let _browser = browser::acquire_reported(&settings, || true, waiting).await?;
            observe_article(port, &settings, &a).await
        }
        Err(error) => Err(error),
    };
    match result {
        Ok(s) => store::record(data, id, None, ResultEntry::Success(&s))?,
        Err(e) => {
            let f = failure(&a, e.to_string())?;
            store::record(data, id, None, ResultEntry::Failed(&f))?;
            return Err(e);
        }
    }
    history(data, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn slot_boundaries() {
        let t = 10 * DAY;
        let check = |age, interval| due(t - age, t, t, Some(t - interval));
        assert!(check(2 * DAY - 1, 1));
        assert!(!check(2 * DAY, DAY - 1));
        assert!(check(2 * DAY, DAY));
        assert!(check(4 * DAY, DAY));
        assert!(!check(4 * DAY + 1, DAY));
        assert!(!check(1, 0));
        assert!(due(t - 3 * DAY, t, t, None));
    }
    #[test]
    fn partial_values_never_fill_history() -> ImportResult<()> {
        let read = |day, v| parse(format!("2026-12-{day}T05:08:00Z"), &v);
        assert!(read(19, json!({}))?.is_none());
        let h = present(vec![
            read(21, json!({"点赞":0,"浏览":"2.5K"}))?.unwrap(),
            read(20, json!({"回复":12}))?.unwrap(),
            read(19, json!({"收藏":3,"回复":2}))?.unwrap(),
        ]);
        assert_eq!(
            h.rows[0].values,
            [Some("2.5K".into()), Some("0".into()), None, None, None]
        );
        assert_eq!(h.latest[2], Some(("3".into(), h.rows[2].at)));
        assert_eq!(h.latest[3], Some(("12".into(), h.rows[1].at)));
        Ok(())
    }
}
