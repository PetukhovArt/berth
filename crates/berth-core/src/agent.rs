use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::{cli_profiles::ANTIGRAVITY_DATA_DIR, model_access::ModelApi};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    #[default]
    Claude,
    Codex,
    Cursor,
    #[serde(rename = "opencode")]
    OpenCode,
    Grok,
    Acp,
    Antigravity,
}

impl AgentKind {
    pub const NATIVE: [AgentKind; 4] = [
        AgentKind::Claude,
        AgentKind::Codex,
        AgentKind::Grok,
        AgentKind::Antigravity,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Cursor => "cursor",
            AgentKind::OpenCode => "opencode",
            AgentKind::Grok => "grok",
            AgentKind::Antigravity => "antigravity",
            AgentKind::Acp => "acp",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "claude" => AgentKind::Claude,
            "codex" => AgentKind::Codex,
            "cursor" => AgentKind::Cursor,
            "opencode" => AgentKind::OpenCode,
            "grok" => AgentKind::Grok,
            "antigravity" => AgentKind::Antigravity,
            "acp" => AgentKind::Acp,
            _ => return None,
        })
    }

    pub fn label(&self) -> &'static str {
        match self {
            AgentKind::Claude => "Claude",
            AgentKind::Codex => "Codex",
            AgentKind::Cursor => "Cursor",
            AgentKind::OpenCode => "OpenCode",
            AgentKind::Grok => "Grok",
            AgentKind::Antigravity => "Antigravity",
            AgentKind::Acp => "ACP",
        }
    }

    pub fn is_named_profile(provider_id: &str) -> bool {
        crate::claude_profiles::is_profile(provider_id)
            || crate::codex_profiles::is_profile(provider_id)
            || crate::cli_profiles::kind(provider_id).is_some()
    }

    pub fn of_provider(provider_id: &str) -> AgentKind {
        if crate::claude_profiles::is_profile(provider_id) {
            return AgentKind::Claude;
        }
        if crate::codex_profiles::is_profile(provider_id) {
            return AgentKind::Codex;
        }
        if let Some(kind) = crate::cli_profiles::kind(provider_id) {
            return kind;
        }
        Self::NATIVE
            .into_iter()
            .find(|kind| kind.as_str() == provider_id)
            .unwrap_or(AgentKind::Acp)
    }

    pub fn of_chat_row(self, provider_id: Option<&str>) -> AgentKind {
        match (self, provider_id) {
            (AgentKind::Acp, Some(id)) => Self::of_provider(id),
            _ => self,
        }
    }

    pub fn program(&self) -> Option<&'static str> {
        match self {
            AgentKind::Claude => Some("claude"),
            AgentKind::Codex => Some("codex"),
            AgentKind::Grok => Some("grok"),
            AgentKind::Antigravity => Some("agy"),
            AgentKind::Cursor | AgentKind::OpenCode | AgentKind::Acp => None,
        }
    }

    pub fn model_apis(&self) -> &'static [ModelApi] {
        match self {
            AgentKind::Claude => &[ModelApi::Anthropic],
            AgentKind::Codex
            | AgentKind::Cursor
            | AgentKind::OpenCode
            | AgentKind::Grok
            | AgentKind::Antigravity
            | AgentKind::Acp => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    Chat,
    #[default]
    Terminal,
}

impl Backend {
    pub fn as_str(&self) -> &'static str {
        match self {
            Backend::Chat => "chat",
            Backend::Terminal => "terminal",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "chat" => Backend::Chat,
            "terminal" => Backend::Terminal,
            _ => return None,
        })
    }

    pub fn of(kind: AgentKind, stored: Option<&str>) -> Self {
        let before_the_column = if kind == AgentKind::Acp {
            Backend::Chat
        } else {
            Backend::Terminal
        };
        stored.and_then(Self::parse).unwrap_or(before_the_column)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum CliProfileAdapter {
    Grok,
    Antigravity,
}

pub(crate) const CLI_PROFILE_FAMILIES: [AgentKind; 2] = [AgentKind::Grok, AgentKind::Antigravity];

impl AgentKind {
    pub(crate) fn cli_profile_adapter(self) -> Option<CliProfileAdapter> {
        match self {
            Self::Grok => Some(CliProfileAdapter::Grok),
            Self::Antigravity => Some(CliProfileAdapter::Antigravity),
            _ => None,
        }
    }
}

impl CliProfileAdapter {
    pub(crate) fn config_key(&self) -> &'static str {
        match self {
            Self::Grok => "grok_profiles",
            Self::Antigravity => "antigravity_profiles",
        }
    }

    pub(crate) fn credential_location(&self, home: &Path) -> (std::path::PathBuf, bool) {
        match self {
            Self::Grok => (home.join("auth.json"), false),
            Self::Antigravity => (self.data_dir(home), true),
        }
    }

    pub(crate) fn data_dir(&self, home: &Path) -> std::path::PathBuf {
        match self {
            Self::Grok => home.to_path_buf(),
            Self::Antigravity => home.join(ANTIGRAVITY_DATA_DIR),
        }
    }
    pub(crate) fn arguments(&self, home: &Path) -> Vec<std::ffi::OsString> {
        match self {
            Self::Grok => vec![
                "--leader-socket".into(),
                home.join("leader.sock").into_os_string(),
            ],
            Self::Antigravity => vec![
                "--gemini-dir".into(),
                home.as_os_str().to_os_string(),
                "--app-data-dir".into(),
                ANTIGRAVITY_DATA_DIR.into(),
            ],
        }
    }
    pub(crate) fn auth_env(&self) -> &'static [&'static str] {
        match self {
            Self::Grok => &[
                "XAI_API_KEY",
                "GROK_CODE_XAI_API_KEY",
                "GROK_DEPLOYMENT_KEY",
                "GROK_AUTH_PATH",
                "GROK_CONFIG",
                "GROK_CONFIG_PATH",
            ],
            Self::Antigravity => &[
                "GEMINI_API_KEY",
                "GOOGLE_API_KEY",
                "GOOGLE_APPLICATION_CREDENTIALS",
                "GOOGLE_GENAI_USE_VERTEXAI",
                "AGY_CLI_AUTH_TYPE",
                "AGY_ACP_AUTH_TYPE",
            ],
        }
    }

    pub(crate) fn profile_env(&self, home: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
        let at_home = || home.as_os_str().to_os_string();
        match self {
            Self::Grok => vec![
                ("GROK_HOME", at_home()),
                ("GROK_AUTH_PATH", home.join("auth.json").into_os_string()),
            ],
            Self::Antigravity => vec![
                ("GEMINI_HOME", at_home()),
                ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1".into()),
                ("AGY_ACP_FORCE_FILE_STORAGE", "1".into()),
            ],
        }
    }
}
