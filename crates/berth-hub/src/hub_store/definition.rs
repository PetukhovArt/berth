use super::path::PermissionArea;
use crate::rights::Refusal;
use berth_core::definitions::{parse_definition, Scope};

pub(crate) fn checked(path: &str, area: &PermissionArea, text: &str) -> Result<(), Refusal> {
    let Some(stem) = definition_stem(path) else {
        return Ok(());
    };
    let definition = parse_definition(text, Some(stem)).map_err(|errors| {
        let reasons: Vec<String> = errors.iter().map(ToString::to_string).collect();
        Refusal::Invalid(format!(
            "`{path}` is not a valid Definition: {}",
            reasons.join("; ")
        ))
    })?;
    let folder = match area {
        PermissionArea::Org => Scope::Org,
        PermissionArea::Workspace(id) => Scope::Workspace((*id).to_owned()),
        PermissionArea::Member(_) => Scope::Personal,
    };
    if definition.scope != folder {
        return Err(Refusal::Invalid(format!(
            "`{path}` has scope `{}`, but its folder takes `{folder}` Definitions",
            definition.scope
        )));
    }
    Ok(())
}

pub(crate) fn is_definition(path: &str) -> bool {
    definition_stem(path).is_some()
}

fn definition_stem(path: &str) -> Option<&str> {
    let (folder, file) = path.rsplit_once('/')?;
    if folder.rsplit('/').next() != Some("definitions") {
        return None;
    }
    file.strip_suffix(".yaml")
}
