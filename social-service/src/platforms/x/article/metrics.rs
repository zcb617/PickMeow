use super::super::{check_page, Interruption};
use super::{sleep, timeout, Duration, ImportResult, Path, Settings, Tab};
use serde_json::{json, Value};

async fn read(tab: &mut Tab, handle: &str, url: &str) -> ImportResult<Value> {
    tab.navigate(url).await?;
    let script = format!(
        "({})({}, ({}))",
        include_str!("read.js"),
        json!({"handle":handle,"detail":url,"metricsOnly":true}),
        include_str!("dom.js")
    );
    let mut previous = Value::Null;
    for _ in 0..40 {
        sleep(Duration::from_millis(500)).await;
        let mut row = tab.evaluate(script.clone()).await?;
        check_page(&row)?;
        if row["paywall"] == true {
            return Err(super::Paywall.into());
        }
        if row["url"] != url {
            previous = Value::Null;
            continue;
        }
        let metrics = row["metrics"].take();
        if metrics.as_object().is_some_and(|m| !m.is_empty()) && previous == metrics {
            return Ok(metrics);
        }
        previous = metrics;
    }
    Err("未读到原帖的互动数据，已保留上次记录，请稍后重试".into())
}

#[derive(Default)]
pub(crate) struct ReviewPage(Option<Tab>);

impl ReviewPage {
    pub(crate) async fn close(&mut self) -> ImportResult<()> {
        if let Some(tab) = self.0.take() {
            tab.close()
                .await
                .map_err(|e| Interruption::Pause(e.to_string()))?;
        }
        Ok(())
    }
    pub(crate) async fn observe(
        &mut self,
        settings: Settings,
        port: Option<&Path>,
        handle: &str,
        url: &str,
    ) -> ImportResult<(String, Value)> {
        let tab = match &mut self.0 {
            Some(tab) => {
                sleep(super::super::short_post::xbrowser::author_delay()).await;
                tab
            }
            None => self.0.insert(
                Tab::open(settings, port)
                    .await
                    .map_err(|e| Interruption::Pause(e.to_string()))?,
            ),
        };
        let result = timeout(Duration::from_secs(60), read(tab, handle, url)).await;
        let at = chrono::Utc::now().to_rfc3339();
        match result {
            Ok(Ok(values)) => Ok((at, values)),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("更新互动数据超时，已保留上次记录，请稍后重试".into()),
        }
    }
}
