use super::super::metrics;
use super::{
    author, Batch, BrowserSession, Control, Event, ImportResult, Interruption, Path, Round,
};
use crate::services::archive::{article_service, ArticleService};
use crate::{
    models::metrics::{Review, Schedule},
    repositories::archive::metrics::{self as store, ResultEntry},
};

impl Batch {
    pub(super) async fn review(
        &self,
        data: &Path,
        port: Option<&Path>,
        session: &mut BrowserSession<'_>,
        round: &Round,
        plan: Schedule,
        notify: &impl Fn(Event) -> bool,
    ) -> ImportResult<()> {
        let queue = metrics::queue(data, &round.handles, round.started, plan.slot)?;
        store::plan(data, plan.run, queue.len())?;
        let mut progress = Review {
            planned: queue.len(),
            ..Default::default()
        };
        let publish = |p: &Review| {
            if !notify(Event::Review {
                progress: p.clone(),
            }) {
                article_service().control(self, Control::Stop)
            }
        };
        publish(&progress);
        let mut page = crate::platforms::x::article::ReviewPage::default();
        let result = async {
            for a in queue {
                let mut reason = None;
                loop {
                    if reason.is_some() || self.signal() != Control::Continue {
                        page.close().await?;
                    }
                    if !self.ready(reason.take(), session, notify).await? {
                        return Ok(());
                    }
                    let observed =
                        metrics::observe(&mut page, data, port, session.settings, &a).await;
                    if observed.is_err() {
                        page.close().await?;
                    }
                    match observed {
                        Ok(s) => {
                            store::record(data, &a.id, Some(plan), ResultEntry::Success(&s))?;
                            progress.success += 1;
                        }
                        Err(e) => match e.downcast_ref::<Interruption>() {
                            Some(Interruption::Pause(message)) => {
                                reason = Some(message.clone());
                                continue;
                            }
                            Some(Interruption::Skip(_)) => {
                                store::record(
                                    data,
                                    &a.id,
                                    Some(plan),
                                    ResultEntry::Skipped(author::now_ms()?),
                                )?;
                                progress.skipped += 1;
                            }
                            None => {
                                let f = metrics::failure(&a, e.to_string())?;
                                store::record(data, &a.id, Some(plan), ResultEntry::Failed(&f))?;
                                progress.failures.insert(0, f);
                            }
                        },
                    }
                    publish(&progress);
                    break;
                }
            }
            Ok(())
        }
        .await;
        page.close().await.and(result)
    }
}
