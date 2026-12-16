//! Console CLI for testing and diagnosing a running ge-bridge (`ge-bridge-cli.exe doctor`).
//! It talks to the local server over HTTP with the stored pairing token; it never starts the server.

use base64::Engine;
use ge_bridge::harness::{self, HarnessStatus, LinkCtx};
use ge_bridge::http_client::{self, SendError};
use ge_bridge::{config, logview, omb, state};
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

const HELP: &str = "ge-bridge-cli: test and diagnose a running ge-bridge

USAGE: ge-bridge-cli <command> [options]

COMMANDS
  doctor                     Check server, token, extension, Gemini tab, models, and harness links
  status                     One-screen summary of the running server
  models [--refresh] [--default ID]
                             List models (cached 24 h); --refresh rescans the Gemini model picker now;
                             --default ID sets the model used when a harness sends none
  tabs                       List the Gemini tabs and API lanes the server can use
  chat <prompt> [--model M]  Send one prompt through /v1/chat/completions and print the answer
  image <prompt> [--size WxH] [--out FILE]
                             Generate one image through /v1/images/generations (default out: image-<time>.png)
  logs [--ext] [-n N] [--level L] [--grep TEXT] [--json]
                             Show the last N entries (default 30) of server.log, or extension.log with --ext,
                             one readable line each in local time. --level debug|info|warn|error is the
                             lowest level shown (default info; debug shows everything), --grep keeps
                             entries containing TEXT, --json prints the raw JSON lines
  acp                        Run as an ACP agent on stdio (for OpenMausBot customAcp / Zed)
  link [--list|--all|<id>] [--config PATH]
                             Detect or auto-configure harnesses (openmausbot, openbot, claude-code, zed,
                             opencode, hermes). Use --config PATH for a non-default config file.
  link-openmausbot           Write or refresh the OpenMausBot instance and image provider
  env [openai|anthropic] [--shell sh|powershell|dotenv]
                             Print ready-to-paste settings (base URL, API key, model) for a harness
  token                      Print the pairing token (keep it private)
  help                       Show this help

FIRST RUN
  1. Start the server (ge-bridge.exe on Windows, ./ge-bridge on Linux/macOS).
  2. Load the extension folder in Chrome or Edge and sign in to Gemini Enterprise.
  3. ge-bridge-cli doctor     shows what is still missing and the next step.
  4. ge-bridge-cli env        prints the settings to paste into your harness.

Port and data folder follow GE_BRIDGE_PORT and GE_BRIDGE_DATA_DIR, like the server.";

struct Client {
    port: u16,
    token: String,
}

struct Reply {
    status: u16,
    body: Value,
}

impl Client {
    fn new() -> Self {
        let (port, token) = http_client::local_endpoint();
        Self { port, token }
    }

    /// Minimal HTTP/1.0 client: the server answers with a plain body and closes, so no chunking.
    fn call(&self, method: &str, path: &str, body: Option<&Value>, timeout_secs: u64) -> Result<Reply, String> {
        let mut stream = http_client::send(self.port, &self.token, method, path, body, Duration::from_secs(timeout_secs))
            .map_err(|e| match e {
                SendError::Connect(e) => format!("ge-bridge is not running on 127.0.0.1:{} ({e})", self.port),
                SendError::Write(e) => e.to_string(),
            })?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).map_err(|e| format!("no answer from ge-bridge: {e}"))?;
        let text = String::from_utf8_lossy(&raw);
        let (head, rest) = text.split_once("\r\n\r\n").ok_or("malformed HTTP answer")?;
        let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        Ok(Reply { status, body: serde_json::from_str(rest).unwrap_or(Value::String(rest.to_string())) })
    }

    fn get(&self, path: &str) -> Result<Reply, String> {
        self.call("GET", path, None, 15)
    }
}

fn error_message(r: &Reply) -> String {
    r.body
        .pointer("/error/message")
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or_else(|| format!("HTTP {}", r.status))
}

fn age(secs: Option<u64>) -> String {
    match secs {
        None => "never".into(),
        Some(s) if s < 3600 => format!("{} min ago", s / 60),
        Some(s) => format!("{:.1} h ago", s as f64 / 3600.0),
    }
}

fn status(c: &Client) -> Result<Value, String> {
    let r = c.get("/api/status")?;
    match r.status {
        200 => Ok(r.body),
        401 => Err("the stored token was rejected (401). Is this the same Windows user and data folder as the server?".into()),
        _ => Err(error_message(&r)),
    }
}

fn cmd_doctor(c: &Client) -> bool {
    let mut ok = true;
    // The first failed check's fix, repeated at the end as the one thing to do next.
    let mut first_fix: Option<String> = None;
    let mut check = |pass: bool, good: String, bad: String| {
        if pass {
            println!("  ✔ {good}");
        } else {
            println!("  ✘ {bad}");
            if first_fix.is_none() {
                first_fix = Some(bad.clone());
            }
            ok = false;
        }
    };

    println!("ge-bridge doctor (127.0.0.1:{})", c.port);
    let health = c.get("/api/health");
    check(
        matches!(&health, Ok(r) if r.status == 200),
        match &health {
            Ok(r) => format!("server answers (version {})", r.body["version"].as_str().unwrap_or("?")),
            Err(_) => String::new(),
        },
        match &health {
            Err(e) => format!("{e}. {}", http_client::start_hint()),
            Ok(r) => format!("health check returned HTTP {}", r.status),
        },
    );
    if health.is_err() {
        return false;
    }

    let st = match status(c) {
        Ok(s) => {
            check(true, "pairing token accepted".into(), String::new());
            s
        }
        Err(e) => {
            check(false, String::new(), e);
            return false;
        }
    };

    check(
        st["extensionConnected"] == true,
        "browser extension connected".into(),
        format!(
            "browser extension not connected: in Chrome or Edge open chrome://extensions, turn on Developer mode, click Load unpacked and pick {}",
            http_client::extension_dir().map(|d| d.display().to_string()).unwrap_or_else(|| "the extension folder".into())
        ),
    );
    let browser = st["browserTabs"].as_u64().unwrap_or(0);
    check(
        browser > 0,
        format!("{browser} Gemini browser tab(s) open"),
        "no Gemini tab open: open your Gemini Enterprise page and sign in (API lanes still work without one)".into(),
    );
    check(
        st["geminiTargetSet"] == true,
        "Gemini home URL known".into(),
        "Gemini home URL unknown: open your Gemini Enterprise home page once".into(),
    );
    let models = st["models"].as_array().map(Vec::len).unwrap_or(0);
    let model_age = st["modelsAgeSecs"].as_u64();
    let default_model = st["defaultModel"].as_str().unwrap_or("default");
    check(
        models > 0 && model_age.is_some(),
        format!("{models} models, scanned {}; default {default_model}", age(model_age)),
        "models never scanned from Gemini: click 🔄 Models on the page pill, or run `ge-bridge-cli models --refresh`".into(),
    );

    // Check all supported harnesses
    let ctx = LinkCtx::from_runtime(c.port, &c.token, default_model, true);
    for h in harness::detect_all(&ctx) {
        match h.status {
            HarnessStatus::Linked => println!("  ✔ {} linked", h.name),
            HarnessStatus::Outdated => {
                println!("  ✘ {} config is outdated (port/token/exe changed): run `ge-bridge-cli link {}`", h.name, h.id);
                ok = false;
            }
            HarnessStatus::Unlinked => {
                println!("  · {} detected but not linked: run `ge-bridge-cli link {}`", h.name, h.id);
            }
            HarnessStatus::NotInstalled | HarnessStatus::ManualOnly => {}
        }
    }

    if ok {
        println!("All checks passed. Next: `ge-bridge-cli env` prints the settings for your harness.");
    } else {
        println!("Some checks failed; see above.");
        if let Some(fix) = first_fix {
            println!("Next: {}", fix.split_once(": ").map(|(_, f)| f).unwrap_or(&fix));
        }
    }
    ok
}

/// `ge-bridge-cli env`: the three settings every harness needs, ready to paste.
fn cmd_env(c: &Client, which: &str, shell: Option<&str>) -> Result<(), String> {
    let shell = shell.unwrap_or(if cfg!(windows) { "powershell" } else { "sh" });
    let line = |k: &str, v: &str| -> Result<String, String> {
        Ok(match shell {
            "sh" | "bash" | "zsh" => format!("export {k}='{v}'"),
            "powershell" | "pwsh" | "ps" => format!("$env:{k} = '{v}'"),
            "dotenv" | "env" => format!("{k}={v}"),
            other => return Err(format!("unknown --shell `{other}`; use sh, powershell or dotenv")),
        })
    };
    // The model is only a hint; the server falls back to the default when it is offline.
    let model = status(c).ok().and_then(|st| st["defaultModel"].as_str().map(String::from)).unwrap_or_else(|| "default".into());
    let openai = which.is_empty() || which == "openai";
    let anthropic = which.is_empty() || which == "anthropic";
    if !openai && !anthropic {
        return Err(format!("unknown harness kind `{which}`; use openai or anthropic"));
    }
    if openai {
        println!("# OpenAI-style tools (Hermes, Cline, Roo Code, Continue, Aider, OpenWebUI, SDKs)");
        println!("{}", line("OPENAI_BASE_URL", &format!("http://127.0.0.1:{}/v1", c.port))?);
        println!("{}", line("OPENAI_API_KEY", &c.token)?);
        println!("{}", line("OPENAI_MODEL", &model)?);
    }
    if openai && anthropic {
        println!();
    }
    if anthropic {
        println!("# Anthropic-style tools (Claude Code). No /v1 at the end of the base URL.");
        println!("{}", line("ANTHROPIC_BASE_URL", &format!("http://127.0.0.1:{}", c.port))?);
        println!("{}", line("ANTHROPIC_AUTH_TOKEN", &c.token)?);
    }
    Ok(())
}

fn cmd_link(c: &Client, target: &str, all: bool, list: bool, custom_config: Option<&str>) -> Result<(), String> {
    if list || (!all && target.is_empty()) {
        let r = c.get("/api/harnesses")?;
        if r.status != 200 {
            return Err(error_message(&r));
        }
        println!("{:<15} {:<24} {:<10} {:<14} {}", "ID", "HARNESS", "PROTOCOL", "STATUS", "CONFIG");
        for h in r.body["harnesses"].as_array().into_iter().flatten() {
            println!(
                "{:<15} {:<24} {:<10} {:<14} {}",
                h["id"].as_str().unwrap_or(""),
                h["name"].as_str().unwrap_or(""),
                h["protocol"].as_str().unwrap_or(""),
                h["status"].as_str().unwrap_or(""),
                h["config_path"].as_str().unwrap_or("(manual)"),
            );
        }
        println!("\nRun `ge-bridge-cli link <id>` or `ge-bridge-cli link --all` to auto-configure.");
        return Ok(());
    }

    if all {
        let r = c.call("POST", "/api/harnesses/link", Some(&json!({ "all": true })), 15)?;
        if r.status != 200 {
            return Err(error_message(&r));
        }
        let linked = r.body["linked"].as_array().cloned().unwrap_or_default();
        let errors = r.body["errors"].as_array().cloned().unwrap_or_default();
        if linked.is_empty() && errors.is_empty() {
            println!("All detected harnesses are already linked (run `ge-bridge-cli link --list` to inspect).");
        }
        for rep in linked {
            println!("  ✔ {} -> {} ({})", rep["name"].as_str().unwrap_or(""), rep["path"].as_str().unwrap_or(""), rep["message"].as_str().unwrap_or(""));
        }
        for err in &errors {
            eprintln!("  ✘ {}", err.as_str().unwrap_or("unknown error"));
        }
        return if errors.is_empty() { Ok(()) } else { Err("Some harnesses failed to link".into()) };
    }

    let mut payload = json!({ "id": target });
    if let Some(p) = custom_config {
        payload["path"] = json!(p);
    }
    let r = c.call("POST", "/api/harnesses/link", Some(&payload), 15)?;
    if r.status != 200 {
        return Err(error_message(&r));
    }
    let rep = &r.body["report"];
    println!(
        "Linked {}: {}\n{}",
        rep["name"].as_str().unwrap_or(target),
        rep["path"].as_str().unwrap_or(""),
        rep["message"].as_str().unwrap_or("")
    );
    Ok(())
}

fn cmd_status(c: &Client) -> Result<(), String> {
    let st = status(c)?;
    println!("server        127.0.0.1:{}", c.port);
    println!("extension     {}", if st["extensionConnected"] == true { "connected" } else { "not connected" });
    println!("tabs          {} browser, {} total", st["browserTabs"], st["tabList"].as_array().map(Vec::len).unwrap_or(0));
    println!("default model {}", st["defaultModel"].as_str().unwrap_or("?"));
    println!("models        {} (scanned {})", st["models"].as_array().map(Vec::len).unwrap_or(0), age(st["modelsAgeSecs"].as_u64()));
    println!("gemini url    {}", if st["geminiTargetSet"] == true { "known" } else { "unknown" });
    Ok(())
}

fn cmd_models(c: &Client, refresh: bool, set_default: Option<&str>) -> Result<(), String> {
    if let Some(id) = set_default {
        let st = status(c)?;
        let known = st["models"].as_array().into_iter().flatten().any(|m| m["id"].as_str() == Some(id));
        if !known && id != "auto" {
            return Err(format!("`{id}` is not in the model list; run `ge-bridge-cli models` to see the ids"));
        }
        let r = c.call("POST", "/api/prefs", Some(&json!({ "defaultModel": id })), 15)?;
        if r.status != 200 {
            return Err(error_message(&r));
        }
        println!("Default model set to {id}.");
    }
    if refresh {
        let before = status(c)?["modelsAgeSecs"].as_u64();
        let r = c.call("POST", "/api/refresh-models", Some(&json!({})), 15)?;
        if r.body["sent"] != true {
            return Err("could not reach the extension to rescan (is it connected?)".into());
        }
        println!("Rescanning the Gemini model picker...");
        let mut done = false;
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(500));
            let now = status(c)?["modelsAgeSecs"].as_u64();
            if now.is_some() && (before.is_none() || now < before || now == Some(0)) {
                done = true;
                break;
            }
        }
        if !done {
            println!("No new list within 10 s (is a Gemini tab open?). Showing the cached list.");
        }
    }
    let st = status(c)?;
    let default = st["defaultModel"].as_str().unwrap_or("");
    println!("Models (scanned {}, reused for 24 h):", age(st["modelsAgeSecs"].as_u64()));
    for m in st["models"].as_array().into_iter().flatten() {
        let id = m["id"].as_str().unwrap_or("");
        println!("  {} {:<28} {}", if id == default { "*" } else { " " }, id, m["display_name"].as_str().unwrap_or(""));
    }
    println!("* = default (used for `default`, `auto`, claude-* and gpt-* requests)");
    Ok(())
}

fn cmd_tabs(c: &Client) -> Result<(), String> {
    let st = status(c)?;
    let list = st["tabList"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        println!("No Gemini tabs reported by the extension.");
    }
    for t in list {
        println!("  #{:<8} {}", t["tabId"], t["label"].as_str().unwrap_or(""));
    }
    Ok(())
}

fn cmd_chat(c: &Client, prompt: &str, model: &str) -> Result<(), String> {
    let body = json!({ "model": model, "stream": false, "messages": [{ "role": "user", "content": prompt }] });
    let r = c.call("POST", "/v1/chat/completions", Some(&body), 300)?;
    if r.status != 200 {
        return Err(error_message(&r));
    }
    println!("[{}]", r.body["model"].as_str().unwrap_or(model));
    println!("{}", r.body.pointer("/choices/0/message/content").and_then(Value::as_str).unwrap_or(""));
    Ok(())
}

fn cmd_image(c: &Client, prompt: &str, size: Option<&str>, out: Option<PathBuf>) -> Result<(), String> {
    let mut body = json!({ "model": ge_bridge::omb::link::IMAGE_MODEL_ID, "prompt": prompt, "response_format": "b64_json", "n": 1 });
    if let Some(s) = size {
        body["size"] = json!(s);
    }
    println!("Generating (this can take up to two minutes)...");
    let r = c.call("POST", "/v1/images/generations", Some(&body), 130)?;
    if r.status != 200 {
        return Err(error_message(&r));
    }
    let b64 = r.body.pointer("/data/0/b64_json").and_then(Value::as_str).ok_or("no b64_json in the answer")?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| format!("bad base64: {e}"))?;
    let ext = if bytes.starts_with(&[0xff, 0xd8]) { "jpg" } else if bytes.starts_with(b"RIFF") { "webp" } else { "png" };
    let path = out.unwrap_or_else(|| PathBuf::from(format!("image-{}.{ext}", state::now_secs())));
    std::fs::write(&path, &bytes).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    println!("Saved {} ({} KB)", path.display(), bytes.len() / 1024);
    Ok(())
}

fn cmd_logs(ext: bool, n: usize, level: Option<&str>, grep: Option<&str>, json: bool) -> Result<(), String> {
    let filter = logview::Filter { min_level: level.map(logview::parse_level).transpose()?.unwrap_or(1), grep: grep.map(str::to_string) };
    config::init(config::RuntimeConfig::from_env());
    let path = state::logs_dir().join(if ext { "extension.log" } else { "server.log" });
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let lines = logview::render(&text, &filter, n, json, logview::local_utc_offset_secs());
    if lines.is_empty() {
        println!("(no entries match in {})", path.display());
    }
    for l in lines {
        println!("{l}");
    }
    Ok(())
}

/// `--name value` from the remaining args; the rest are positional and joined into the prompt.
fn split_args(args: &[String]) -> (Vec<String>, std::collections::HashMap<String, String>, Vec<String>) {
    let mut pos = Vec::new();
    let mut opts = std::collections::HashMap::new();
    let mut flags = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if matches!(a.as_str(), "--model" | "--size" | "--out" | "-o" | "-n" | "--level" | "--grep" | "--config" | "--default" | "--shell") && i + 1 < args.len() {
            opts.insert(a.trim_start_matches('-').to_string(), args[i + 1].clone());
            i += 2;
            continue;
        }
        if a.starts_with("--") {
            flags.push(a.clone());
        } else {
            pos.push(a.clone());
        }
        i += 1;
    }
    (pos, opts, flags)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    };
    // ACP clients probe `<cli> --version` (OpenMausBot runs `ge-bridge-cli acp --version`) before spawning.
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("ge-bridge-cli {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if cmd == "acp" {
        return ge_bridge::acp::run();
    }
    let (pos, opts, flags) = split_args(&args[1..]);
    let prompt = pos.join(" ");

    let result: Result<(), String> = match cmd {
        "doctor" => return if cmd_doctor(&Client::new()) { ExitCode::SUCCESS } else { ExitCode::FAILURE },
        "status" => cmd_status(&Client::new()),
        "models" => cmd_models(&Client::new(), flags.iter().any(|f| f == "--refresh"), opts.get("default").map(String::as_str)),
        "env" => cmd_env(&Client::new(), &prompt, opts.get("shell").map(String::as_str)),
        "tabs" => cmd_tabs(&Client::new()),
        "chat" if !prompt.is_empty() => cmd_chat(&Client::new(), &prompt, opts.get("model").map(String::as_str).unwrap_or("default")),
        "image" if !prompt.is_empty() => cmd_image(
            &Client::new(),
            &prompt,
            opts.get("size").map(String::as_str),
            opts.get("out").or_else(|| opts.get("o")).map(PathBuf::from),
        ),
        "logs" => cmd_logs(
            flags.iter().any(|f| f == "--ext"),
            opts.get("n").and_then(|v| v.parse().ok()).unwrap_or(30),
            opts.get("level").map(String::as_str),
            opts.get("grep").map(String::as_str),
            flags.iter().any(|f| f == "--json"),
        ),
        "link" => cmd_link(
            &Client::new(),
            &prompt,
            flags.iter().any(|f| f == "--all"),
            flags.iter().any(|f| f == "--list"),
            opts.get("config").map(String::as_str),
        ),
        "link-openmausbot" => {
            let c = Client::new();
            c.call("POST", "/api/link-openmausbot", Some(&json!({})), 15).and_then(|r| {
                if r.status == 200 {
                    println!("Linked: {}. Restart OpenMausBot to load it.", r.body["path"].as_str().unwrap_or("OpenMausBot config"));
                    match r.body["movedBots"].as_u64() {
                        Some(n) => println!("{n} bot/thread settings moved from `{}` to `{}`.", omb::link::OLD_INSTANCE, omb::link::ACP_INSTANCE),
                        None => println!("OpenMausBot is running, so bots.json was left alone: quit OpenMausBot and run this again to move bots to `{}`.", omb::link::ACP_INSTANCE),
                    }
                    Ok(())
                } else {
                    Err(error_message(&r))
                }
            })
        }
        "token" => {
            println!("{}", Client::new().token);
            Ok(())
        }
        "help" | "--help" | "-h" => {
            println!("{HELP}");
            Ok(())
        }
        "chat" | "image" => Err(format!("`{cmd}` needs a prompt, e.g. ge-bridge-cli {cmd} \"a red apple\"")),
        other => Err(format!("unknown command `{other}`; run `ge-bridge-cli help`")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
