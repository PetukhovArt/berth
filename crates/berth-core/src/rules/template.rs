use super::ast::Path;

pub fn placeholders(text: &str) -> Result<Vec<Path>, String> {
    let mut paths = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find("{{") {
        let after = &rest[open + 2..];
        let close = after
            .find("}}")
            .ok_or_else(|| "a `{{` has no closing `}}`".to_owned())?;
        let inner = after[..close].trim();
        if inner.is_empty() {
            return Err("`{{}}` names no path".to_owned());
        }
        paths.push(Path(inner.to_owned()));
        rest = &after[close + 2..];
    }
    Ok(paths)
}
