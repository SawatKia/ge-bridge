//! Pluggable auto-detection and 1-click configuration for AI coding harnesses
//! (OpenMausBot, OpenBot, Claude Code, Zed, OpenCode, Hermes, Cursor/Cline).

pub mod targets;

use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessStatus {
    NotInstalled,
    Unlinked,
    Linked,
    /// Config exists for ge-bridge, but port, token, or instance format is stale.
    Outdated,
    /// App stores secrets in encrypted storage (e.g. VS Code SecretStorage); copy config instead.
    ManualOnly,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarnessInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub protocol: &'static str,
    pub can_auto_link: bool,
    pub status: HarnessStatus,
    pub config_path: Option<String>,
    pub hint: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkReport {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub message: String,
    pub needs_restart: bool,
}

pub struct LinkCtx<'a> {
    pub port: u16,
    pub token: &'a str,
    pub default_model: &'a str,
    pub enable_tools: bool,
    /// Executable path for ACP (`ge-bridge-cli.exe` or fallback `ge-bridge.exe`).
    pub acp_exe: String,
    /// Arguments for ACP (`["acp"]` or `["--acp"]`).
    pub acp_args: Vec<String>,
}

impl<'a> LinkCtx<'a> {
    pub fn from_runtime(port: u16, token: &'a str, default_model: &'a str, enable_tools: bool) -> Self {
        let (acp_exe, acp_args) = acp_cli_command();
        Self { port, token, default_model, enable_tools, acp_exe, acp_args }
    }

    pub fn acp_cli_string(&self) -> String {
        format!("\"{}\" {}", self.acp_exe, self.acp_args.join(" "))
    }

    pub fn openai_base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    pub fn anthropic_base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

pub trait Harness: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn protocol(&self) -> &'static str;
    fn can_auto_link(&self) -> bool {
        true
    }
    fn config_path(&self) -> Option<PathBuf>;
    fn detect(&self, ctx: &LinkCtx) -> HarnessStatus;
    fn link(&self, ctx: &LinkCtx, custom_path: Option<&Path>) -> Result<LinkReport, String>;
    fn manual_hint(&self, ctx: &LinkCtx) -> String;
}

/// Returns `(executable_path, args)` for running the ACP agent.
pub fn acp_cli_command() -> (String, Vec<String>) {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ge-bridge.exe"));
    let cli = exe.with_file_name(if cfg!(windows) { "ge-bridge-cli.exe" } else { "ge-bridge-cli" });
    if cli.exists() {
        (cli.display().to_string(), vec!["acp".into()])
    } else {
        (exe.display().to_string(), vec!["--acp".into()])
    }
}

/// Ordered registry of all supported harnesses.
pub fn all() -> Vec<Box<dyn Harness>> {
    vec![
        Box::new(targets::OpenMausBot),
        Box::new(targets::OpenBot),
        Box::new(targets::ClaudeCode),
        Box::new(targets::Zed),
        Box::new(targets::OpenCode),
        Box::new(targets::Hermes),
        Box::new(targets::ManualOpenAI),
    ]
}

pub fn find(id: &str) -> Option<Box<dyn Harness>> {
    all().into_iter().find(|h| h.id().eq_ignore_ascii_case(id))
}

pub fn detect_all(ctx: &LinkCtx) -> Vec<HarnessInfo> {
    all()
        .into_iter()
        .map(|h| HarnessInfo {
            id: h.id(),
            name: h.name(),
            protocol: h.protocol(),
            can_auto_link: h.can_auto_link(),
            status: h.detect(ctx),
            config_path: h.config_path().map(|p| p.display().to_string()),
            hint: h.manual_hint(ctx),
        })
        .collect()
}

pub fn link_by_id(id: &str, ctx: &LinkCtx, custom_path: Option<&Path>) -> Result<LinkReport, String> {
    let h = find(id).ok_or_else(|| {
        let ids: Vec<&str> = all().iter().map(|x| x.id()).collect();
        format!("Unknown harness '{id}'. Available: {}", ids.join(", "))
    })?;
    h.link(ctx, custom_path)
}

/// Auto-links every detected (installed) auto-linkable harness that is Unlinked or Outdated.
pub fn link_all_detected(ctx: &LinkCtx) -> (Vec<LinkReport>, Vec<String>) {
    let mut linked = Vec::new();
    let mut errors = Vec::new();
    for h in all() {
        if !h.can_auto_link() {
            continue;
        }
        match h.detect(ctx) {
            HarnessStatus::Unlinked | HarnessStatus::Outdated => match h.link(ctx, None) {
                Ok(rep) => linked.push(rep),
                Err(e) => errors.push(format!("{}: {e}", h.name())),
            },
            _ => {}
        }
    }
    (linked, errors)
}

/// Reads a JSON/JSONC file (or starts with `{}`), writes a `.bak` backup, applies `patch`, and writes pretty JSON.
pub fn patch_json_file(
    path: &Path,
    patch: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let mut root: Value = if path.exists() {
        let raw = fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let mut bak = path.as_os_str().to_os_string();
        bak.push(".bak");
        let _ = fs::write(PathBuf::from(bak), &raw);
        let cleaned = strip_jsonc(&raw);
        serde_json::from_str(&cleaned)
            .map_err(|e| format!("{} is not valid JSON: {e}", path.display()))?
    } else {
        json!({})
    };
    patch(&mut root)?;
    let formatted = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    fs::write(path, format!("{formatted}\n"))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Updates or appends `KEY=VALUE` pairs in a `.env` file while preserving comments and other keys.
pub fn patch_env_file(path: &Path, pairs: &[(&str, String)]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let existing = if path.exists() {
        let raw = fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let mut bak = path.as_os_str().to_os_string();
        bak.push(".bak");
        let _ = fs::write(PathBuf::from(bak), &raw);
        raw
    } else {
        String::new()
    };

    let mut seen = vec![false; pairs.len()];
    let mut out_lines: Vec<String> = Vec::new();
    for line in existing.lines() {
        let trimmed = line.trim_start();
        let mut replaced = false;
        if !trimmed.starts_with('#') {
            if let Some((k, _)) = trimmed.split_once('=') {
                let k = k.trim();
                for (i, (target_k, target_v)) in pairs.iter().enumerate() {
                    if k == *target_k {
                        out_lines.push(format!("{target_k}={target_v}"));
                        seen[i] = true;
                        replaced = true;
                        break;
                    }
                }
            }
        }
        if !replaced {
            out_lines.push(line.to_string());
        }
    }
    for (i, (k, v)) in pairs.iter().enumerate() {
        if !seen[i] {
            out_lines.push(format!("{k}={v}"));
        }
    }
    let content = format!("{}\n", out_lines.join("\n"));
    fs::write(path, content).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas before `}` or `]`.
pub fn strip_jsonc(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut no_comments = String::with_capacity(input.len());
    let mut i = 0;
    let mut in_str = false;
    let mut esc = false;

    while i < chars.len() {
        let c = chars[i];
        if in_str {
            no_comments.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
            no_comments.push(c);
            i += 1;
        } else if c == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
        } else {
            no_comments.push(c);
            i += 1;
        }
    }

    // Remove trailing commas before '}' or ']' outside strings.
    let c2: Vec<char> = no_comments.chars().collect();
    let mut out = String::with_capacity(no_comments.len());
    let mut in_str = false;
    let mut esc = false;
    for idx in 0..c2.len() {
        let c = c2[idx];
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(c);
            continue;
        }
        if c == ',' {
            let mut look = idx + 1;
            while look < c2.len() && c2[look].is_whitespace() {
                look += 1;
            }
            if look < c2.len() && (c2[look] == '}' || c2[look] == ']') {
                continue;
            }
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_jsonc_handles_comments_urls_and_trailing_commas() {
        let raw = r#"{
            // top comment
            "url": "http://127.0.0.1:8787/v1", /* inline */
            "arr": [1, 2,],
        }"#;
        let v: Value = serde_json::from_str(&strip_jsonc(raw)).unwrap();
        assert_eq!(v["url"], "http://127.0.0.1:8787/v1");
        assert_eq!(v["arr"], json!([1, 2]));
    }

    #[test]
    fn patch_env_updates_in_place_and_appends_missing() {
        let dir = std::env::temp_dir().join(format!("ge-harness-env-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = dir.join(".env");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&p, "# keep comment\nFOO=bar\nOPENAI_API_KEY=old\n").unwrap();

        patch_env_file(
            &p,
            &[
                ("OPENAI_BASE_URL", "http://127.0.0.1:8787/v1".into()),
                ("OPENAI_API_KEY", "new_tok".into()),
            ],
        )
        .unwrap();

        let got = fs::read_to_string(&p).unwrap();
        assert!(got.contains("# keep comment"));
        assert!(got.contains("FOO=bar"));
        assert!(got.contains("OPENAI_API_KEY=new_tok"));
        assert!(got.contains("OPENAI_BASE_URL=http://127.0.0.1:8787/v1"));
        assert!(!got.contains("OPENAI_API_KEY=old"));
        assert!(dir.join(".env.bak").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
