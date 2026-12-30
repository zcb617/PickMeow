use super::{store, ImportResult, Path};
use crate::models::batch::Operation;

pub fn start(kind: &str, target: String, article: Option<String>) -> ImportResult<Operation> {
    Ok(Operation {
        started: super::super::author::now_ms()?,
        kind: kind.into(),
        target,
        article,
        outcome: "success".into(),
        summary: String::new(),
        message: None,
    })
}

pub fn finish<T>(
    data: &Path,
    mut op: Operation,
    result: ImportResult<T>,
    describe: impl FnOnce(&mut Operation, &T),
) -> ImportResult<T> {
    match &result {
        Ok(value) => describe(&mut op, value),
        // Stopping before acquiring the browser did not start a collection attempt.
        Err(error) if error.is::<super::super::browser::WaitStopped>() => return result,
        Err(error) => {
            op.outcome = "failed".into();
            op.message = Some(error.to_string());
        }
    }
    if let Err(error) = store::operations::save(data, &op) {
        let context = op.message.as_deref().unwrap_or("操作已完成");
        return Err(format!("{context}；任务历史写入失败：{error}").into());
    }
    result
}

pub fn media(op: &mut Operation, saved: usize, planned: usize, issues: &[String]) {
    op.summary = format!("补齐 {saved} / {planned} 项");
    if !issues.is_empty() || saved < planned {
        op.outcome = if saved == 0 { "failed" } else { "partial" }.into();
        op.message = Some(issues.join("；"));
    }
}
