use serde::Serialize;

pub type CommandResult<T> = Result<ApiResponse<T>, ApiResponse<()>>;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct ApiResponse<T> {
    code: u16,
    message: String,
    data: T,
    #[cfg_attr(any(test, feature = "bindings"),
        specta(type = Option<std::collections::BTreeMap<String, specta_typescript::Unknown>>)
    )]
    extend_data: Option<serde_json::Map<String, serde_json::Value>>,
}

impl<T> ApiResponse<T> {
    pub fn success(data: T) -> Self {
        Self {
            code: 200,
            message: "操作成功".into(),
            data,
            extend_data: None,
        }
    }

    pub fn from_result<E: Into<ApiResponse<()>>>(result: Result<T, E>) -> CommandResult<T> {
        result.map(Self::success).map_err(Into::into)
    }
}

impl ApiResponse<()> {
    pub fn error(code: u16, message: &str) -> Self {
        Self {
            code,
            message: message.into(),
            data: (),
            extend_data: None,
        }
    }
}
impl From<String> for ApiResponse<()> {
    fn from(message: String) -> Self {
        Self {
            code: 500,
            message,
            data: (),
            extend_data: None,
        }
    }
}

impl From<&str> for ApiResponse<()> {
    fn from(message: &str) -> Self {
        Self::from(message.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ipc_export_verifies_response_wire_values() {
        assert_eq!(
            serde_json::to_value(ApiResponse::success(())).unwrap(),
            json!({"code":200,"message":"操作成功","data":null,"extendData":null})
        );
        assert_eq!(
            serde_json::to_value(ApiResponse::from("查询失败")).unwrap(),
            json!({"code":500,"message":"查询失败","data":null,"extendData":null})
        );
        let mut response = ApiResponse::success(false);
        response.extend_data = Some([("attempts".into(), json!(0))].into_iter().collect());
        assert_eq!(
            serde_json::to_value(response).unwrap(),
            json!({"code":200,"message":"操作成功","data":false,"extendData":{"attempts":0}})
        );
    }
}
