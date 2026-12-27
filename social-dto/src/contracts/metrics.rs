use super::JsInteger;
use crate::models::metrics::History;
use serde::Serialize;

#[derive(Serialize)]
#[serde(transparent)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct JsMillis(JsInteger);

impl TryFrom<i64> for JsMillis {
    type Error = &'static str;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        JsInteger::try_from(value)
            .map(Self)
            .map_err(|_| "互动观测时间超出前端安全整数范围")
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct MetricObservation {
    at: JsMillis,
    values: [Option<String>; 5],
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct MetricHistory {
    rows: Vec<MetricObservation>,
    latest: [Option<(String, JsMillis)>; 5],
}

impl TryFrom<History> for MetricHistory {
    type Error = &'static str;

    fn try_from(history: History) -> Result<Self, Self::Error> {
        let mut rows = Vec::with_capacity(history.rows.len());
        for row in history.rows {
            rows.push(MetricObservation {
                at: row.at.try_into()?,
                values: row.values,
            });
        }
        let mut latest = [const { None }; 5];
        for (i, entry) in history.latest.into_iter().enumerate() {
            if let Some((value, at)) = entry {
                latest[i] = Some((value, at.try_into()?));
            }
        }
        Ok(Self { rows, latest })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::metrics::Observation;
    use serde_json::json;

    fn history(at: i64, previous: i64) -> History {
        History {
            rows: vec![Observation {
                at,
                values: [
                    Some("1.2K".into()),
                    Some("0".into()),
                    None,
                    Some("3".into()),
                    Some("4".into()),
                ],
            }],
            latest: [
                Some(("1.2K".into(), at)),
                Some(("0".into(), at)),
                Some(("2".into(), previous)),
                Some(("3".into(), at)),
                Some(("4".into(), at)),
            ],
        }
    }

    #[test]
    fn ipc_history_preserves_positions_null_and_each_observation_time() {
        let dto = MetricHistory::try_from(history(10, 7)).unwrap();
        assert_eq!(
            serde_json::to_value(dto).unwrap(),
            json!({
                "rows":[{"at":10, "values":["1.2K", "0", null, "3", "4"]}],
                "latest":[["1.2K",10],["0",10],["2",7],["3",10],["4",10]]
            })
        );
    }

    #[test]
    fn ipc_rejects_unsafe_millis_in_either_location() {
        const MAX: i64 = (1 << 53) - 1;
        for value in [-MAX, 0, MAX] {
            let dto = MetricHistory::try_from(history(value, value)).unwrap();
            assert_eq!(serde_json::to_value(dto).unwrap()["rows"][0]["at"], value);
        }
        for value in [i64::MIN, -MAX - 1, MAX + 1, i64::MAX] {
            assert!(MetricHistory::try_from(history(value, 0)).is_err());
            assert!(MetricHistory::try_from(history(0, value)).is_err());
        }
    }
}
