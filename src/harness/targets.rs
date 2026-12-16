//! Concrete harness adapters for OpenMausBot, OpenBot, Claude Code, Zed, OpenCode, Hermes, and manual OpenAI clients.

use super::{patch_env_file, patch_json_file, strip_jsonc, Harness, HarnessStatus, LinkCtx, LinkReport};
use crate::omb::link as omb_link;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn read_jsonc(path: &Path) -> Option<Value> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&strip_jsonc(&raw)).ok()
}

// ============================================================================
// 1. OpenMausBot (~/.openmausbot/config.json)
// ============================================================================
pub struct OpenMausBot;

impl Harness for OpenMausBot {
    fn id(&self) -> &'static str {
        "openmausbot"
    }
    fn name(&self) -> &'static str {
        "OpenMausBot (ACP)"
    }
    fn protocol(&self) -> &'static str {
        "acp"
    }
    fn config_path(&self) -> Option<PathBuf> {
        Some(dirs::home_dir()?.join(".openmausbot").join("config.json"))
    }

    fn detect(&self, ctx: &LinkCtx) -> HarnessStatus {
        let Some(path) = self.config_path() else {
            return HarnessStatus::NotInstalled;
        };
        if !path.parent().is_some_and(Path::exists) {
            return HarnessStatus::NotInstalled;
        }
        let Some(cfg) = read_jsonc(&path) else {
            return HarnessStatus::Unlinked;
        };
        let cli = cfg["instances"][omb_link::ACP_INSTANCE]["config"]["cli"]
            .as_str()
            .unwrap_or("");
        if cli.is_empty() {
            return if cfg["instances"].get(omb_link::OLD_INSTANCE).is_some() {
                HarnessStatus::Outdated
            } else {
                HarnessStatus::Unlinked
            };
        }
        let exe_ok = Path::new(&ctx.acp_exe).exists() && cli.contains(&ctx.acp_exe);
        let img = &cfg["imageGen"];
        let img_stale = img["primary"]["provider"] == "custom"
            && img["customUrl"].as_str().is_some_and(|u| u.starts_with("http://127.0.0.1:"))
            && (img["customUrl"].as_str() != Some(ctx.openai_base_url().as_str())
                || img["customApiKey"].as_str() != Some(ctx.token));
        if exe_ok && !img_stale && cfg["instances"].get(omb_link::OLD_INSTANCE).is_none() {
            HarnessStatus::Linked
        } else {
            HarnessStatus::Outdated
        }
    }

    fn link(&self, ctx: &LinkCtx, custom_path: Option<&Path>) -> Result<LinkReport, String> {
        let out = match custom_path {
            Some(p) => {
                let dir = if p.is_file() || p.extension().is_some() {
                    p.parent().unwrap_or(p)
                } else {
                    p
                };
                omb_link::link_in(dir, &ctx.acp_cli_string(), ctx.port, ctx.token, false)?
            }
            None => omb_link::link_openmausbot(ctx.port, ctx.token, ctx.default_model, ctx.enable_tools)?,
        };
        let msg = match out.moved_bots {
            Some(n) => format!("ACP engine set, {n} bot setting(s) migrated. Restart OpenMausBot."),
            None => "ACP engine set (OpenMausBot is running; quit & re-run to migrate bots.json).".into(),
        };
        Ok(LinkReport {
            id: self.id().into(),
            name: self.name().into(),
            path: out.path,
            message: msg,
            needs_restart: true,
        })
    }

    fn manual_hint(&self, ctx: &LinkCtx) -> String {
        format!("Custom ACP CLI: {}", ctx.acp_cli_string())
    }
}

// ============================================================================
// 2. OpenBot (~/.openbot/config.json, supports --config override)
// ============================================================================
pub struct OpenBot;

impl Harness for OpenBot {
    fn id(&self) -> &'static str {
        "openbot"
    }
    fn name(&self) -> &'static str {
        "OpenBot"
    }
    fn protocol(&self) -> &'static str {
        "openai"
    }
    fn config_path(&self) -> Option<PathBuf> {
        Some(dirs::home_dir()?.join(".openbot").join("config.json"))
    }

    fn detect(&self, ctx: &LinkCtx) -> HarnessStatus {
        let Some(path) = self.config_path() else {
            return HarnessStatus::NotInstalled;
        };
        if !path.parent().is_some_and(Path::exists) {
            return HarnessStatus::NotInstalled;
        }
        let Some(cfg) = read_jsonc(&path) else {
            return HarnessStatus::Unlinked;
        };
        let base = cfg.pointer("/providers/ge-bridge/baseUrl").and_then(Value::as_str);
        let key = cfg.pointer("/providers/ge-bridge/apiKey").and_then(Value::as_str);
        match (base, key) {
            (Some(u), Some(k)) if u == ctx.openai_base_url() && k == ctx.token => HarnessStatus::Linked,
            (Some(_), _) => HarnessStatus::Outdated,
            _ => HarnessStatus::Unlinked,
        }
    }

    fn link(&self, ctx: &LinkCtx, custom_path: Option<&Path>) -> Result<LinkReport, String> {
        let path = custom_path
            .map(PathBuf::from)
            .or_else(|| self.config_path())
            .ok_or("Could not locate user home directory")?;
        patch_json_file(&path, |root| {
            if !root.get("providers").is_some_and(Value::is_object) {
                root["providers"] = json!({});
            }
            root["providers"]["ge-bridge"] = json!({
                "type": "openai-compatible",
                "displayName": "Gemini Enterprise (GeBridge)",
                "baseUrl": ctx.openai_base_url(),
                "apiKey": ctx.token,
                "defaultModel": ctx.default_model
            });
            Ok(())
        })?;
        Ok(LinkReport {
            id: self.id().into(),
            name: self.name().into(),
            path,
            message: "Configured ge-bridge provider in OpenBot. Restart OpenBot.".into(),
            needs_restart: true,
        })
    }

    fn manual_hint(&self, ctx: &LinkCtx) -> String {
        format!(
            "OPENAI_BASE_URL={}\nOPENAI_API_KEY={}\nMODEL={}",
            ctx.openai_base_url(),
            ctx.token,
            ctx.default_model
        )
    }
}

// ============================================================================
// 3. Claude Code (~/.claude/settings.json)
// ============================================================================
pub struct ClaudeCode;

impl Harness for ClaudeCode {
    fn id(&self) -> &'static str {
        "claude-code"
    }
    fn name(&self) -> &'static str {
        "Claude Code"
    }
    fn protocol(&self) -> &'static str {
        "anthropic"
    }
    fn config_path(&self) -> Option<PathBuf> {
        Some(dirs::home_dir()?.join(".claude").join("settings.json"))
    }

    fn detect(&self, ctx: &LinkCtx) -> HarnessStatus {
        let Some(path) = self.config_path() else {
            return HarnessStatus::NotInstalled;
        };
        if !path.parent().is_some_and(Path::exists) {
            return HarnessStatus::NotInstalled;
        }
        let Some(cfg) = read_jsonc(&path) else {
            return HarnessStatus::Unlinked;
        };
        let url = cfg.pointer("/env/ANTHROPIC_BASE_URL").and_then(Value::as_str);
        let tok = cfg.pointer("/env/ANTHROPIC_AUTH_TOKEN").and_then(Value::as_str);
        match (url, tok) {
            (Some(u), Some(t)) if u == ctx.anthropic_base_url() && t == ctx.token => HarnessStatus::Linked,
            (Some(u), _) if u.starts_with("http://127.0.0.1:") => HarnessStatus::Outdated,
            _ => HarnessStatus::Unlinked,
        }
    }

    fn link(&self, ctx: &LinkCtx, custom_path: Option<&Path>) -> Result<LinkReport, String> {
        let path = custom_path
            .map(PathBuf::from)
            .or_else(|| self.config_path())
            .ok_or("Could not locate user home directory")?;
        patch_json_file(&path, |root| {
            if !root.get("env").is_some_and(Value::is_object) {
                root["env"] = json!({});
            }
            root["env"]["ANTHROPIC_BASE_URL"] = json!(ctx.anthropic_base_url());
            root["env"]["ANTHROPIC_AUTH_TOKEN"] = json!(ctx.token);
            Ok(())
        })?;
        Ok(LinkReport {
            id: self.id().into(),
            name: self.name().into(),
            path,
            message: "Updated ~/.claude/settings.json. Restart Claude Code.".into(),
            needs_restart: true,
        })
    }

    fn manual_hint(&self, ctx: &LinkCtx) -> String {
        format!(
            "ANTHROPIC_BASE_URL={}\nANTHROPIC_AUTH_TOKEN={}",
            ctx.anthropic_base_url(),
            ctx.token
        )
    }
}

// ============================================================================
// 4. Zed (%APPDATA%\Zed\settings.json via ACP)
// ============================================================================
pub struct Zed;

impl Harness for Zed {
    fn id(&self) -> &'static str {
        "zed"
    }
    fn name(&self) -> &'static str {
        "Zed (ACP)"
    }
    fn protocol(&self) -> &'static str {
        "acp"
    }
    fn config_path(&self) -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("Zed").join("settings.json"))
    }

    fn detect(&self, ctx: &LinkCtx) -> HarnessStatus {
        let Some(path) = self.config_path() else {
            return HarnessStatus::NotInstalled;
        };
        if !path.parent().is_some_and(Path::exists) {
            return HarnessStatus::NotInstalled;
        }
        let Some(cfg) = read_jsonc(&path) else {
            return HarnessStatus::Unlinked;
        };
        match cfg.pointer("/agent_servers/ge-bridge/command").and_then(Value::as_str) {
            Some(cmd) if cmd == ctx.acp_exe => HarnessStatus::Linked,
            Some(_) => HarnessStatus::Outdated,
            None => HarnessStatus::Unlinked,
        }
    }

    fn link(&self, ctx: &LinkCtx, custom_path: Option<&Path>) -> Result<LinkReport, String> {
        let path = custom_path
            .map(PathBuf::from)
            .or_else(|| self.config_path())
            .ok_or("Could not locate Zed config directory")?;
        patch_json_file(&path, |root| {
            if !root.get("agent_servers").is_some_and(Value::is_object) {
                root["agent_servers"] = json!({});
            }
            root["agent_servers"]["ge-bridge"] = json!({
                "command": ctx.acp_exe,
                "args": ctx.acp_args
            });
            Ok(())
        })?;
        Ok(LinkReport {
            id: self.id().into(),
            name: self.name().into(),
            path,
            message: "Added ge-bridge ACP agent to Zed settings.json.".into(),
            needs_restart: false,
        })
    }

    fn manual_hint(&self, ctx: &LinkCtx) -> String {
        format!(
            "{{\"agent_servers\":{{\"ge-bridge\":{{\"command\":\"{}\",\"args\":{:?}}}}}}}",
            ctx.acp_exe, ctx.acp_args
        )
    }
}

// ============================================================================
// 5. OpenCode (~/.config/opencode/opencode.json)
// ============================================================================
pub struct OpenCode;

impl Harness for OpenCode {
    fn id(&self) -> &'static str {
        "opencode"
    }
    fn name(&self) -> &'static str {
        "OpenCode"
    }
    fn protocol(&self) -> &'static str {
        "openai"
    }
    fn config_path(&self) -> Option<PathBuf> {
        Some(dirs::home_dir()?.join(".config").join("opencode").join("opencode.json"))
    }

    fn detect(&self, ctx: &LinkCtx) -> HarnessStatus {
        let Some(path) = self.config_path() else {
            return HarnessStatus::NotInstalled;
        };
        if !path.parent().is_some_and(Path::exists) {
            return HarnessStatus::NotInstalled;
        }
        let Some(cfg) = read_jsonc(&path) else {
            return HarnessStatus::Unlinked;
        };
        let url = cfg.pointer("/provider/ge-bridge/options/baseURL").and_then(Value::as_str);
        let key = cfg.pointer("/provider/ge-bridge/options/apiKey").and_then(Value::as_str);
        match (url, key) {
            (Some(u), Some(k)) if u == ctx.openai_base_url() && k == ctx.token => HarnessStatus::Linked,
            (Some(_), _) => HarnessStatus::Outdated,
            _ => HarnessStatus::Unlinked,
        }
    }

    fn link(&self, ctx: &LinkCtx, custom_path: Option<&Path>) -> Result<LinkReport, String> {
        let path = custom_path
            .map(PathBuf::from)
            .or_else(|| self.config_path())
            .ok_or("Could not locate OpenCode config directory")?;
        patch_json_file(&path, |root| {
            if !root.get("provider").is_some_and(Value::is_object) {
                root["provider"] = json!({});
            }
            root["provider"]["ge-bridge"] = json!({
                "npm": "@ai-sdk/openai-compatible",
                "name": "Gemini Enterprise (GeBridge)",
                "options": {
                    "baseURL": ctx.openai_base_url(),
                    "apiKey": ctx.token
                },
                "models": {
                    ctx.default_model: { "name": ctx.default_model }
                }
            });
            Ok(())
        })?;
        Ok(LinkReport {
            id: self.id().into(),
            name: self.name().into(),
            path,
            message: "Added ge-bridge provider to OpenCode config.".into(),
            needs_restart: true,
        })
    }

    fn manual_hint(&self, ctx: &LinkCtx) -> String {
        format!("baseURL: {} | apiKey: {}", ctx.openai_base_url(), ctx.token)
    }
}

// ============================================================================
// 6. Hermes (~/.hermes/.env)
// ============================================================================
pub struct Hermes;

impl Harness for Hermes {
    fn id(&self) -> &'static str {
        "hermes"
    }
    fn name(&self) -> &'static str {
        "Hermes"
    }
    fn protocol(&self) -> &'static str {
        "openai"
    }
    fn config_path(&self) -> Option<PathBuf> {
        Some(dirs::home_dir()?.join(".hermes").join(".env"))
    }

    fn detect(&self, ctx: &LinkCtx) -> HarnessStatus {
        let Some(path) = self.config_path() else {
            return HarnessStatus::NotInstalled;
        };
        if !path.parent().is_some_and(Path::exists) {
            return HarnessStatus::NotInstalled;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            return HarnessStatus::Unlinked;
        };
        let has_url = raw.lines().any(|l| l.trim() == format!("OPENAI_BASE_URL={}", ctx.openai_base_url()));
        let has_tok = raw.lines().any(|l| l.trim() == format!("OPENAI_API_KEY={}", ctx.token));
        if has_url && has_tok {
            HarnessStatus::Linked
        } else if raw.contains("OPENAI_BASE_URL=http://127.0.0.1:") {
            HarnessStatus::Outdated
        } else {
            HarnessStatus::Unlinked
        }
    }

    fn link(&self, ctx: &LinkCtx, custom_path: Option<&Path>) -> Result<LinkReport, String> {
        let path = custom_path
            .map(PathBuf::from)
            .or_else(|| self.config_path())
            .ok_or("Could not locate user home directory")?;
        patch_env_file(
            &path,
            &[
                ("OPENAI_BASE_URL", ctx.openai_base_url()),
                ("OPENAI_API_KEY", ctx.token.to_string()),
            ],
        )?;
        Ok(LinkReport {
            id: self.id().into(),
            name: self.name().into(),
            path,
            message: "Updated ~/.hermes/.env with GeBridge endpoint and token.".into(),
            needs_restart: true,
        })
    }

    fn manual_hint(&self, ctx: &LinkCtx) -> String {
        format!(
            "OPENAI_BASE_URL={}\nOPENAI_API_KEY={}",
            ctx.openai_base_url(),
            ctx.token
        )
    }
}

// ============================================================================
// 7. Manual-only OpenAI harnesses (Cursor / Cline / Roo Code)
// ============================================================================
pub struct ManualOpenAI;

impl Harness for ManualOpenAI {
    fn id(&self) -> &'static str {
        "cursor-cline"
    }
    fn name(&self) -> &'static str {
        "Cursor / Cline / Roo Code"
    }
    fn protocol(&self) -> &'static str {
        "openai"
    }
    fn can_auto_link(&self) -> bool {
        false
    }
    fn config_path(&self) -> Option<PathBuf> {
        None
    }
    fn detect(&self, _ctx: &LinkCtx) -> HarnessStatus {
        HarnessStatus::ManualOnly
    }
    fn link(&self, ctx: &LinkCtx, _custom_path: Option<&Path>) -> Result<LinkReport, String> {
        Err(format!(
            "{} stores API keys in encrypted editor storage and cannot be auto-configured. Copy these settings into its OpenAI-Compatible provider:\n{}",
            self.name(),
            self.manual_hint(ctx)
        ))
    }
    fn manual_hint(&self, ctx: &LinkCtx) -> String {
        format!(
            "OPENAI_BASE_URL={}\nOPENAI_API_KEY={}\nMODEL={}",
            ctx.openai_base_url(),
            ctx.token,
            ctx.default_model
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ctx() -> LinkCtx<'static> {
        LinkCtx {
            port: 8787,
            token: "gemb_test_token_1234567890",
            default_model: "gemini-3.8-flash",
            enable_tools: true,
            acp_exe: "C:\\ge-bridge-cli.exe".into(),
            acp_args: vec!["acp".into()],
        }
    }

    fn tmp_file(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ge-harness-target-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.join("config.json")
    }

    #[test]
    fn openbot_links_and_preserves_existing_providers() {
        let p = tmp_file("openbot");
        fs::write(&p, r#"{"providers":{"other":{"apiKey":"keep"}}}"#).unwrap();
        let ctx = test_ctx();
        let rep = OpenBot.link(&ctx, Some(&p)).unwrap();
        assert_eq!(rep.id, "openbot");
        let v: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["providers"]["other"]["apiKey"], "keep");
        assert_eq!(v["providers"]["ge-bridge"]["baseUrl"], "http://127.0.0.1:8787/v1");
        assert_eq!(v["providers"]["ge-bridge"]["apiKey"], ctx.token);
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn claude_code_merges_env_without_clobbering_other_settings() {
        let p = tmp_file("claude");
        fs::write(&p, r#"{"theme":"dark","env":{"CUSTOM":"1"}}"#).unwrap();
        let ctx = test_ctx();
        ClaudeCode.link(&ctx, Some(&p)).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["env"]["CUSTOM"], "1");
        assert_eq!(v["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:8787");
        assert_eq!(v["env"]["ANTHROPIC_AUTH_TOKEN"], ctx.token);
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn zed_handles_jsonc_and_writes_agent_server() {
        let p = tmp_file("zed");
        fs::write(&p, "{\n  // Zed user settings\n  \"theme\": \"One Dark\",\n}\n").unwrap();
        let ctx = test_ctx();
        Zed.link(&ctx, Some(&p)).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["theme"], "One Dark");
        assert_eq!(v["agent_servers"]["ge-bridge"]["command"], "C:\\ge-bridge-cli.exe");
        assert_eq!(v["agent_servers"]["ge-bridge"]["args"], json!(["acp"]));
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn opencode_and_hermes_link_cleanly() {
        let p_oc = tmp_file("opencode");
        let ctx = test_ctx();
        OpenCode.link(&ctx, Some(&p_oc)).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&p_oc).unwrap()).unwrap();
        assert_eq!(v["provider"]["ge-bridge"]["options"]["baseURL"], "http://127.0.0.1:8787/v1");
        let _ = fs::remove_dir_all(p_oc.parent().unwrap());

        let p_h = tmp_file("hermes");
        Hermes.link(&ctx, Some(&p_h)).unwrap();
        let env_txt = fs::read_to_string(&p_h).unwrap();
        assert!(env_txt.contains("OPENAI_BASE_URL=http://127.0.0.1:8787/v1"));
        assert!(env_txt.contains("OPENAI_API_KEY=gemb_test_token_1234567890"));
        let _ = fs::remove_dir_all(p_h.parent().unwrap());
    }
}
