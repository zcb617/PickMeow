use crate::models::ImportResult;

/// Strict three-part release numbers shared by desktop and engine contracts.
pub(super) fn parse(value: &str) -> ImportResult<[u64; 3]> {
    let mut parts = value.split('.');
    let mut result = [0; 3];
    for n in &mut result {
        let part = parts.next().ok_or("版本号不完整")?;
        *n = part.parse()?;
        if n.to_string() != part {
            return Err("版本号格式错误".into());
        }
    }
    if parts.next().is_some() {
        return Err("版本号格式错误".into());
    }
    Ok(result)
}
