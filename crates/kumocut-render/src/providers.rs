use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ffmpeg::RenderError;

/// Compliant 4-layer multi-provider / multi-account registry:
///   ProviderConfig -> AccountProfile -> ModelProfile -> WorkflowPreset
///
/// Strict security & compliance guarantees:
/// - Never copies, reads, extracts, or forges CLI auth tokens.
/// - Never auto-rotates accounts to evade quotas or rate limits.
/// - Stores only env-var names, keychain references, or isolated `CODEX_HOME` directory paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Codex,
    ClaudeCode,
    Agy,
    OpenAiCompat,
    Gemini,
    EdgeTts,
    LocalWhisper,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    #[serde(default)]
    pub binary: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub supports_isolated_home: bool,
    pub compliance_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AccountAuthMode {
    /// Official isolated `CODEX_HOME` directory (never copies auth tokens between profiles).
    CodexHome { dir: String },
    /// Honest serial official session switching for AGY / desktop-bound CLIs.
    SerialOfficialSession,
    /// References an environment variable name only (secret value is never stored or printed).
    ApiKeyEnv { env_var: String },
    /// References an OS keychain entry metadata pair only.
    KeychainRef { service: String, account: String },
    /// Local / keyless tool (e.g. local FFmpeg Whisper GGML).
    LocalNoAuth,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountProfile {
    pub id: String,
    pub provider_id: String,
    pub label: String,
    pub auth_mode: AccountAuthMode,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelProfile {
    pub id: String,
    pub provider_id: String,
    pub model_name: String,
    pub role: String,
    #[serde(default)]
    pub supports_audio_video: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowPreset {
    pub id: String,
    pub name: String,
    pub planner_model_id: String,
    pub reviewer_model_id: String,
    pub tts_provider_id: String,
    pub asr_provider_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProbeReport {
    pub provider_id: String,
    pub account_id: Option<String>,
    pub binary_found: bool,
    pub binary_path: Option<String>,
    pub credential_ref_ready: bool,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderRegistry {
    pub schema_version: u32,
    pub providers: Vec<ProviderConfig>,
    pub accounts: Vec<AccountProfile>,
    pub models: Vec<ModelProfile>,
    pub workflows: Vec<WorkflowPreset>,
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self::default_builtin()
    }
}

impl ProviderRegistry {
    pub fn default_builtin() -> Self {
        Self {
            schema_version: 1,
            providers: vec![
                ProviderConfig {
                    id: "codex".to_string(),
                    name: "OpenAI Codex CLI".to_string(),
                    kind: ProviderKind::Codex,
                    binary: Some("codex".to_string()),
                    base_url: None,
                    supports_isolated_home: true,
                    compliance_note: "Uses official per-profile CODEX_HOME directories; never copies auth files."
                        .to_string(),
                },
                ProviderConfig {
                    id: "claude_code".to_string(),
                    name: "Claude Code CLI".to_string(),
                    kind: ProviderKind::ClaudeCode,
                    binary: Some("claude".to_string()),
                    base_url: None,
                    supports_isolated_home: false,
                    compliance_note: "Uses official CLI session or ANTHROPIC_API_KEY env reference only."
                        .to_string(),
                },
                ProviderConfig {
                    id: "agy".to_string(),
                    name: "Google Antigravity (AGY)".to_string(),
                    kind: ProviderKind::Agy,
                    binary: Some("agy".to_string()),
                    base_url: None,
                    supports_isolated_home: false,
                    compliance_note: "Honest serial official session switching only; never copies tokens or evades quotas."
                        .to_string(),
                },
                ProviderConfig {
                    id: "openai_compat".to_string(),
                    name: "OpenAI-Compatible API".to_string(),
                    kind: ProviderKind::OpenAiCompat,
                    binary: None,
                    base_url: Some("https://api.openai.com/v1".to_string()),
                    supports_isolated_home: false,
                    compliance_note: "Stores OPENAI_API_KEY env var reference only.".to_string(),
                },
                ProviderConfig {
                    id: "gemini".to_string(),
                    name: "Google Gemini API".to_string(),
                    kind: ProviderKind::Gemini,
                    binary: None,
                    base_url: Some("https://generativelanguage.googleapis.com/v1beta".to_string()),
                    supports_isolated_home: false,
                    compliance_note: "Stores GEMINI_API_KEY env var reference only.".to_string(),
                },
                ProviderConfig {
                    id: "edge_tts".to_string(),
                    name: "Edge TTS (uvx)".to_string(),
                    kind: ProviderKind::EdgeTts,
                    binary: Some("uvx".to_string()),
                    base_url: None,
                    supports_isolated_home: false,
                    compliance_note: "Invokes edge-tts via uvx for word-boundary narration synthesis."
                        .to_string(),
                },
                ProviderConfig {
                    id: "local_whisper".to_string(),
                    name: "FFmpeg Local Whisper".to_string(),
                    kind: ProviderKind::LocalWhisper,
                    binary: Some("ffmpeg".to_string()),
                    base_url: None,
                    supports_isolated_home: false,
                    compliance_note: "100% offline local GGML Whisper ASR.".to_string(),
                },
            ],
            accounts: vec![
                AccountProfile {
                    id: "acc_agy_serial".to_string(),
                    provider_id: "agy".to_string(),
                    label: "AGY Official Session".to_string(),
                    auth_mode: AccountAuthMode::SerialOfficialSession,
                    enabled: true,
                },
                AccountProfile {
                    id: "acc_openai_env".to_string(),
                    provider_id: "openai_compat".to_string(),
                    label: "OPENAI_API_KEY Env".to_string(),
                    auth_mode: AccountAuthMode::ApiKeyEnv {
                        env_var: "OPENAI_API_KEY".to_string(),
                    },
                    enabled: true,
                },
                AccountProfile {
                    id: "acc_gemini_env".to_string(),
                    provider_id: "gemini".to_string(),
                    label: "GEMINI_API_KEY Env".to_string(),
                    auth_mode: AccountAuthMode::ApiKeyEnv {
                        env_var: "GEMINI_API_KEY".to_string(),
                    },
                    enabled: true,
                },
                AccountProfile {
                    id: "acc_local_whisper".to_string(),
                    provider_id: "local_whisper".to_string(),
                    label: "Local Offline".to_string(),
                    auth_mode: AccountAuthMode::LocalNoAuth,
                    enabled: true,
                },
                AccountProfile {
                    id: "acc_edge_tts".to_string(),
                    provider_id: "edge_tts".to_string(),
                    label: "uvx edge-tts".to_string(),
                    auth_mode: AccountAuthMode::LocalNoAuth,
                    enabled: true,
                },
            ],
            models: vec![
                ModelProfile {
                    id: "mdl_gemini_native_av".to_string(),
                    provider_id: "gemini".to_string(),
                    model_name: "gemini-2.5-pro".to_string(),
                    role: "native_av_reviewer".to_string(),
                    supports_audio_video: true,
                },
                ModelProfile {
                    id: "mdl_agy_director".to_string(),
                    provider_id: "agy".to_string(),
                    model_name: "default".to_string(),
                    role: "director_planner".to_string(),
                    supports_audio_video: true,
                },
                ModelProfile {
                    id: "mdl_codex_script".to_string(),
                    provider_id: "codex".to_string(),
                    model_name: "default".to_string(),
                    role: "timeline_engineer".to_string(),
                    supports_audio_video: false,
                },
            ],
            workflows: vec![WorkflowPreset {
                id: "wf_docu_preserve".to_string(),
                name: "Documentary PreserveOriginal".to_string(),
                planner_model_id: "mdl_agy_director".to_string(),
                reviewer_model_id: "mdl_gemini_native_av".to_string(),
                tts_provider_id: "edge_tts".to_string(),
                asr_provider_id: "local_whisper".to_string(),
            }],
        }
    }

    pub fn load_or_init(path: &Path) -> Result<Self, RenderError> {
        if !path.exists() {
            return Ok(Self::default_builtin());
        }
        let raw = fs::read_to_string(path)?;
        let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let reg: Self = serde_json::from_str(stripped)
            .map_err(|e| RenderError::Timeline(format!("invalid provider registry JSON: {e}")))?;
        Ok(reg)
    }

    pub fn save(&self, path: &Path) -> Result<(), RenderError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| RenderError::Timeline(format!("serialize provider registry: {e}")))?;
        fs::write(path, json)?;
        Ok(())
    }

    pub fn upsert_account(&mut self, profile: AccountProfile) -> Result<(), RenderError> {
        if !self.providers.iter().any(|p| p.id == profile.provider_id) {
            return Err(RenderError::Timeline(format!(
                "unknown provider_id '{}'",
                profile.provider_id
            )));
        }
        if let Some(existing) = self.accounts.iter_mut().find(|a| a.id == profile.id) {
            *existing = profile;
        } else {
            self.accounts.push(profile);
        }
        Ok(())
    }
}

fn find_binary_on_path(bin: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    let exts: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat", ""]
    } else {
        &[""]
    };
    for dir in env::split_paths(&path_var) {
        for ext in exts {
            let candidate = dir.join(format!("{bin}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Probes local binary availability and credential reference readiness WITHOUT ever reading
/// secret values or copying auth tokens.
pub fn probe_provider_account(
    registry: &ProviderRegistry,
    provider_id: &str,
    account_id: Option<&str>,
) -> ProviderProbeReport {
    let Some(provider) = registry.providers.iter().find(|p| p.id == provider_id) else {
        return ProviderProbeReport {
            provider_id: provider_id.to_string(),
            account_id: account_id.map(ToString::to_string),
            binary_found: false,
            binary_path: None,
            credential_ref_ready: false,
            status: "unknown_provider".to_string(),
            detail: format!("provider '{provider_id}' not found in registry"),
        };
    };

    let (binary_found, binary_path) = match provider.binary.as_deref() {
        Some(bin) => match find_binary_on_path(bin) {
            Some(p) => (true, Some(p.to_string_lossy().to_string())),
            None => (false, None),
        },
        None => (true, None),
    };

    let account = match account_id {
        Some(aid) => registry
            .accounts
            .iter()
            .find(|a| a.id == aid && a.provider_id == provider_id),
        None => registry
            .accounts
            .iter()
            .find(|a| a.provider_id == provider_id && a.enabled),
    };

    let (cred_ready, cred_detail) = match account.map(|a| &a.auth_mode) {
        Some(AccountAuthMode::ApiKeyEnv { env_var }) => {
            let set = env::var_os(env_var).is_some_and(|v| !v.is_empty());
            (
                set,
                if set {
                    format!("env '{env_var}' is set (value hidden)")
                } else {
                    format!("env '{env_var}' is not set")
                },
            )
        }
        Some(AccountAuthMode::CodexHome { dir }) => {
            let exists = Path::new(dir).is_dir();
            (
                exists,
                if exists {
                    format!("CODEX_HOME directory exists: {dir}")
                } else {
                    format!("CODEX_HOME directory missing: {dir}")
                },
            )
        }
        Some(AccountAuthMode::SerialOfficialSession) => (
            binary_found,
            "serial official CLI session mode (never copies tokens)".to_string(),
        ),
        Some(AccountAuthMode::KeychainRef { service, account }) => (
            false,
            format!("keychain reference configured ({service}/{account}); probe manually"),
        ),
        Some(AccountAuthMode::LocalNoAuth) => (true, "local tool requires no auth".to_string()),
        None => (false, "no account profile registered".to_string()),
    };

    let status = if binary_found && cred_ready {
        "ready"
    } else if !binary_found {
        "missing_binary"
    } else {
        "needs_auth_ref"
    };

    ProviderProbeReport {
        provider_id: provider_id.to_string(),
        account_id: account.map(|a| a.id.clone()),
        binary_found,
        binary_path,
        credential_ref_ready: cred_ready,
        status: status.to_string(),
        detail: cred_detail,
    }
}
