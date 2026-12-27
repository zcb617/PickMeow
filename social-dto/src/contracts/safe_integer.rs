use serde::{Deserialize, Deserializer, Serialize};

/// JSON numbers crossing the JS boundary must be exact in both directions.
#[derive(Debug, Copy, Clone, Serialize)]
#[serde(transparent)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct JsInteger(
    #[cfg_attr(any(test, feature = "bindings"), specta(type = specta_typescript::Number))] i64,
);

const RANGE_ERROR: &str = "数值超出前端安全整数范围";

impl JsInteger {
    pub fn get(self) -> i64 {
        self.0
    }

    pub fn index(self) -> Result<usize, &'static str> {
        usize::try_from(self.0).map_err(|_| "序号必须是非负且有效的整数")
    }
}

impl TryFrom<i64> for JsInteger {
    type Error = &'static str;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        if value.unsigned_abs() > (1 << 53) - 1 {
            return Err(RANGE_ERROR);
        }
        Ok(Self(value))
    }
}

impl TryFrom<usize> for JsInteger {
    type Error = &'static str;

    fn try_from(value: usize) -> Result<Self, Self::Error> {
        i64::try_from(value).map_err(|_| RANGE_ERROR)?.try_into()
    }
}

impl<'de> Deserialize<'de> for JsInteger {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::try_from(i64::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// Responses keep safe integers numeric and encode larger integers as exact decimals.
#[derive(Serialize)]
#[serde(untagged)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub(super) enum LosslessInteger {
    Number(JsInteger),
    Decimal(String),
}

impl From<i64> for LosslessInteger {
    fn from(value: i64) -> Self {
        match JsInteger::try_from(value) {
            Ok(value) => Self::Number(value),
            Err(_) => Self::Decimal(value.to_string()),
        }
    }
}

impl From<usize> for LosslessInteger {
    fn from(value: usize) -> Self {
        match JsInteger::try_from(value) {
            Ok(value) => Self::Number(value),
            Err(_) => Self::Decimal(value.to_string()),
        }
    }
}
