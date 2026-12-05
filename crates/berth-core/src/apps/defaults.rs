use super::ast::AppManifest;
use super::{app_version, parse_app};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultApp {
    pub name: &'static str,
    pub manifest: &'static str,
    pub html: &'static str,
}

pub static DEFAULT_APPS: [DefaultApp; 1] = [DefaultApp {
    name: "board",
    manifest: include_str!("defaults/board/app.yaml"),
    html: include_str!("defaults/board/index.html"),
}];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shipped {
    pub manifest: AppManifest,
    pub html: String,
    pub version: String,
}

impl DefaultApp {
    pub fn shipped(&self) -> Result<Shipped, String> {
        let manifest =
            parse_app(&self.manifest.replace("\r\n", "\n"), Some(self.name)).map_err(|errors| {
                let reasons: Vec<String> = errors.iter().map(ToString::to_string).collect();
                reasons.join("; ")
            })?;
        let html = self.html.replace("\r\n", "\n");
        let version = app_version(&manifest, &html);
        Ok(Shipped {
            manifest,
            html,
            version,
        })
    }
}

pub fn default_app<'a>(defaults: &'a [DefaultApp], name: &str) -> Option<&'a DefaultApp> {
    defaults.iter().find(|app| app.name == name)
}
