//! On Omarchy, MiniAgent stands in for its Agents bar panel. It reads the same
//! usage records and does everything through the same `omarchy` commands, so the
//! two can never disagree.
use crate::{agents::quote, config::home, usage};
use serde_json::Value;
use std::{fs, path::{Path, PathBuf}, process::Command, sync::OnceLock};

pub struct Act {
    pub id: String,
    pub label: &'static str,
    pub primary: bool,
}

#[derive(Default)]
pub struct Line {
    pub title: String,
    pub sub: String,
    pub status: String,
    pub meters: Vec<usage::Meter>,
    pub acts: Vec<Act>,
}

#[derive(Default)]
pub struct Page {
    pub lines: Vec<Line>,
    pub total: String,
    /// An account is close to its limit, so check again sooner.
    pub near: bool,
    pub default: String,
}

/// Providers the panel's + offers.
pub const PROVIDERS: [&str; 14] = ["claude", "codex", "grok", "agy", "copilot", "cursor", "muse", "opencode", "openrouter", "fireworks", "deepseek", "minimax", "synthetic", "zai"];
const PAYG: [&str; 6] = ["fireworks", "openrouter", "deepseek", "minimax", "synthetic", "zai"];
const DESKTOP: [&str; 7] = ["agy", "claude", "codex", "cursor-agent", "grok", "hermes", "opencode"];
const START: &str = "-- miniagent >>>";
const END: &str = "-- miniagent <<<";

fn found(cmd: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
}

pub fn present() -> bool {
    static HERE: OnceLock<bool> = OnceLock::new();
    *HERE.get_or_init(|| !cfg!(windows) && found("omarchy-agent"))
}

fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(cmd).args(args).output().map_err(|e| format!("{cmd}: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).trim().to_string());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    Err(err.trim().lines().last().map(String::from).unwrap_or_else(|| format!("{cmd} failed")))
}

fn spawn(cmd: &str, args: &[&str]) -> Result<(), String> {
    let mut child = Command::new(cmd).args(args).spawn().map_err(|e| format!("{cmd}: {e}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Omarchy's floating terminal, for anything that asks questions.
pub fn terminal(argv: &[&str]) -> Result<(), String> {
    let line = argv.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
    spawn("omarchy-launch-floating-terminal-with-presentation", &[&line])
}

/// The catalog's id as Omarchy spells it.
pub fn agent_id(id: &str) -> &str {
    match id {
        "cursor" => "cursor-agent",
        "gemini" => "agy",
        other => other,
    }
}

/// And back again, to mark it on the Agents page.
pub fn catalog_id(id: &str) -> &str {
    if id == "cursor-agent" { "cursor" } else { id }
}

pub fn default_agent() -> String {
    run("omarchy-default-agent", &[]).unwrap_or_default()
}

pub fn set_default(id: &str) -> Result<(), String> {
    spawn("omarchy-default-agent", &["--select", agent_id(id)])
}

pub fn launch_default(prompt: &str) -> Result<(), String> {
    if prompt.is_empty() {
        spawn("omarchy-agent", &[])
    } else {
        spawn("omarchy-agent-prompt", &[prompt])
    }
}

/// Share one set of instructions the way Omarchy does, with links.
pub fn instructions(edit: bool) -> Result<(), String> {
    spawn("omarchy-agent-instructions", if edit { &["--edit"] } else { &[] })
}

pub fn studio(kind: &str) -> Result<(), String> {
    spawn("omarchy-studio", &[kind])
}

fn state_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/state")).join("omarchy")
}

fn read(p: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(p).ok()?).ok()
}

/// Seconds since the epoch, honouring a "+02:00" style offset.
fn when(t: &str) -> Option<i64> {
    let base = usage::epoch(t)?;
    let tail = t.get(19..)?;
    let Some(at) = tail.rfind(['+', '-']) else { return Some(base) };
    let part = |r: std::ops::Range<usize>| tail.get(at + r.start..at + r.end).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let offset = part(1..3) * 3600 + part(4..6) * 60;
    Some(if tail.as_bytes()[at] == b'+' { base - offset } else { base + offset })
}

fn meters(limits: &Value, now: i64) -> Vec<usage::Meter> {
    limits.as_array().into_iter().flatten().filter_map(|l| {
        let used = l["percent"].as_f64()?;
        let title = l["title"].as_str().or_else(|| l["label"].as_str()).unwrap_or("Limit").to_string();
        let left = l["resetsAt"].as_str().and_then(when).map(|t| usage::until(t - now)).unwrap_or_default();
        Some(usage::Meter { title, detail: format!("{:.0}%  {left}", used * 100.0), used: used as f32 })
    }).collect()
}

fn money(v: &Value, currency: &Value) -> Option<String> {
    Some(format!("{} {:.2}", currency.as_str().unwrap_or("USD"), v.as_f64()?))
}

fn act(label: &'static str, parts: &[&str]) -> Act {
    Act { id: parts.join("|"), label, primary: label == "Launch" }
}

fn needs_sign_in(status: &str) -> bool {
    matches!(status, "Sign-in expired" | "Waiting for auth")
}

/// The lines for one usage record: one per account, or one for the provider.
fn record_lines(r: &Value, default: &str, now: i64) -> Vec<Line> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let (id, name) = (text(&r["id"]), text(&r["name"]));
    if r["ready"] != true || id.is_empty() || id == "local" {
        return vec![];
    }
    let payg = PAYG.contains(&id.as_str());
    let agent = if payg { "opencode".to_string() } else { agent_id(&id).to_string() };
    let accounts = r["accounts"].as_array().cloned().unwrap_or_default();
    let many = accounts.len() > 1;
    let rows = if many { accounts } else { vec![r.clone()] };
    rows.iter().map(|a| {
        let account = if many { text(&a["id"]) } else { String::new() };
        let active = !many || a["active"] == true;
        let status = text(&a["usageStatusText"]);
        let mut sub = vec![text(&a[if many { "plan" } else { "tierLabel" }])];
        if many {
            sub.push(text(&a["email"]));
        }
        if let Some(m) = money(&r["balance"]["remaining"], &r["balance"]["currency"]) {
            sub.push(format!("{m} left"));
        }
        if let Some(m) = money(&r["spend"]["amount"], &r["spend"]["currency"]) {
            sub.push(format!("{m} spent"));
        }
        let today = r["todayTotalTokens"].as_u64().unwrap_or(0);
        // Local stats are per provider, so only the account in use carries them.
        if today > 0 && active {
            sub.push(format!("{} today", usage::short(today)));
        }
        sub.retain(|s| !s.is_empty());
        let mut acts = Vec::new();
        if payg {
            acts.push(act("Launch", &["provider", &id]));
        } else if !matches!(id.as_str(), "grokbot" | "vibe" | "kimchi" | "ollama") {
            acts.push(if many { act("Launch", &["launch", &agent, &account]) } else { act("Launch", &["launch", &agent]) });
            if DESKTOP.contains(&agent.as_str()) {
                acts.push(act("App", &["desktop", &agent, &account]));
            }
            if !active {
                acts.push(act("Use", &["use", &id, &account]));
            }
        }
        if (default != agent || !active) && !matches!(id.as_str(), "grokbot" | "vibe" | "kimchi" | "ollama") {
            acts.push(act("Set default", &["default", &agent, &id, &account]));
        }
        if many {
            acts.push(act("Rename", &["rename", &id, &account]));
            if a["primary"] != true {
                acts.push(act("Remove", &["remove", &id, &account]));
            }
        }
        if needs_sign_in(&status) && PROVIDERS.contains(&id.as_str()) {
            acts.push(act("Sign in", &["reauth", &id, &account]));
        }
        let label = if many { format!("{name}  {}", text(&a["label"])) } else { name.clone() };
        Line {
            title: if default == agent && active && !payg { format!("{label}  (default)") } else { label },
            sub: sub.join("  ·  "),
            status: [status, text(&a["authHelpText"])].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(": "),
            meters: meters(&a["limits"], now),
            acts,
        }
    }).collect()
}

fn model_lines(status: &Value) -> Vec<Line> {
    status["models"].as_object().into_iter().flatten().filter(|(_, m)| m["kind"] == "text").map(|(recipe, m)| {
        let unit = m["unit"].as_str().unwrap_or("stopped");
        let running = unit == "active" && m["sub_state"] == "running";
        let shared = m["shared"] == true;
        let mut acts = vec![act("Launch", &["local", recipe]), act(if running { "Stop" } else { "Start" }, &["model", if running { "stop" } else { "start" }, recipe])];
        if running {
            acts.push(act(if shared { "Stop sharing" } else { "Share" }, &["share", recipe, if shared { "--off" } else { "" }]));
        }
        acts.push(act("Set default", &["default", "local", "", recipe]));
        acts.push(act("Update", &["model", "update", recipe]));
        acts.push(act("Logs", &["logs", recipe]));
        acts.push(act("Remove", &["model", "remove", recipe]));
        Line {
            title: m["name"].as_str().unwrap_or(recipe).to_string(),
            sub: format!("Local model  ·  {}", if running { "running" } else { unit }),
            acts,
            ..Default::default()
        }
    }).collect()
}

/// Ask Omarchy to refresh the records. It also raises its own limit alerts.
pub fn update(force: bool) {
    let _ = run("omarchy-agent-usage-update", if force { &["--force"] } else { &[] });
    let _ = run("omarchy-models", &["status", "--write"]);
}

pub fn page() -> Page {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let default = default_agent();
    let mut files: Vec<_> = fs::read_dir(state_dir().join("agents/usage")).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    let records: Vec<Value> = files.iter().filter_map(|p| read(p)).collect();
    let mut lines: Vec<Line> = records.iter().flat_map(|r| record_lines(r, &default, now)).collect();
    lines.extend(read(&state_dir().join("agent-local/status.json")).iter().flat_map(model_lines));
    let sum = |f: &dyn Fn(&Value) -> u64| records.iter().map(f).sum::<u64>();
    let today = sum(&|r| r["todayTotalTokens"].as_u64().unwrap_or(0));
    let week = sum(&|r| r["recentDays"].as_array().into_iter().flatten().filter_map(|d| d["messageCount"].as_u64()).sum());
    let prompts = sum(&|r| r["todayPrompts"].as_u64().unwrap_or(0));
    Page {
        near: lines.iter().flat_map(|l| &l.meters).any(|m| m.used >= 0.8),
        total: format!("{} tokens today  ·  {} this week  ·  {prompts} prompts today", usage::short(today), usage::short(week)),
        lines,
        default,
    }
}

/// Do what a button on the page asks. `name` is the account name box.
pub fn act_on(id: &str, name: &str) -> Result<String, String> {
    let p: Vec<&str> = id.split('|').collect();
    let at = |i: usize| p.get(i).copied().unwrap_or_default();
    let done = |r: Result<(), String>, msg: &str| r.map(|_| msg.to_string());
    let name = name.trim();
    match at(0) {
        "launch" if !at(2).is_empty() => done(spawn("omarchy-agent", &["--agent", at(1), "--account", at(2)]), "Launching."),
        "launch" => done(spawn("omarchy-agent", &["--agent", at(1)]), "Launching."),
        "provider" => done(spawn("omarchy-agent", &["--provider", at(1)]), "Launching."),
        "local" => done(spawn("omarchy-agent", &["--local-model", at(1)]), "Launching."),
        "desktop" if !at(2).is_empty() => done(spawn("omarchy-agent-desktop", &[at(1), "--account", at(2)]), "Opening the app."),
        "desktop" => done(spawn("omarchy-agent-desktop", &[at(1)]), "Opening the app."),
        "default" if at(1) == "local" => done(spawn("omarchy-default-agent", &["--select", "local", at(3)]), "Default set."),
        "default" => {
            if !at(3).is_empty() {
                run("omarchy-agent-account-use", &[at(2), at(3)])?;
            }
            run("omarchy-default-agent", &["--select", at(1)]).map(|_| "Default set.".into())
        }
        "use" => run("omarchy-agent-account-use", &[at(1), at(2)]).map(|_| "Switched.".into()),
        "rename" if name.is_empty() => Err("Type the new name in the box first.".into()),
        "rename" => run("omarchy-agent-account-rename", &[at(1), at(2), name]).map(|_| "Renamed.".into()),
        "remove" => done(terminal(&["omarchy-agent-account-remove", at(1), at(2)]), "Confirm in the terminal."),
        "add" if name.is_empty() => done(terminal(&["omarchy-agent-account-add", at(1)]), "Sign in in the terminal."),
        "add" => done(terminal(&["omarchy-agent-account-add", at(1), name]), "Sign in in the terminal."),
        "reauth" if !at(2).is_empty() => done(terminal(&["omarchy-agent-account-add", "--reauth", at(2), at(1)]), "Sign in in the terminal."),
        "reauth" => done(terminal(&["omarchy-agent-account-add", at(1)]), "Sign in in the terminal."),
        "model" if at(1) == "remove" => done(terminal(&["omarchy-models", "remove", at(2)]), "Confirm in the terminal."),
        "model" if at(1) == "update" => run("omarchy-models", &["update", "--detach", at(2)]).map(|_| "Updating.".into()),
        "model" => run("omarchy-models", &[at(1), at(2)]).map(|_| "Done.".into()),
        "share" if at(2).is_empty() => run("omarchy-models", &["share", at(1)]).map(|_| "Shared.".into()),
        "share" => run("omarchy-models", &["share", at(1), at(2)]).map(|_| "Sharing off.".into()),
        "logs" => done(terminal(&["omarchy-models", "logs", at(1)]), "Opened the logs."),
        "addmodel" => done(terminal(&["omarchy-models", "use", "best", "text"]), "Setting up the best model."),
        "pair" if name.is_empty() => Err("Type the other machine's name in the box first.".into()),
        "pair" => done(terminal(&["omarchy-models", "pair", name]), "Pairing."),
        "studio" => done(studio(at(1)), "Opening the studio."),
        "instructions" => done(instructions(true), "Opening your instructions."),
        "replace" => replace(true).map(|_| "Omarchy's panel is off. Super+Ctrl+X opens me.".into()),
        "restore" => replace(false).map(|_| "Omarchy's panel is back.".into()),
        _ => Ok("Refreshed.".into()),
    }
}

fn bindings() -> PathBuf {
    home().join(".config/hypr/bindings.lua")
}

pub fn replaced() -> bool {
    fs::read_to_string(bindings()).is_ok_and(|s| s.contains(START))
}

/// `text` without our block, then with it again if `on`.
fn rebound(text: &str, on: bool) -> String {
    let mut out = match (text.find(START), text.find(END)) {
        (Some(a), Some(b)) if a < b => format!("{}{}", &text[..a], text[b + END.len()..].trim_start_matches('\n')),
        _ => text.to_string(),
    };
    if on {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out += &format!("{START}\nhl.unbind(\"SUPER + CTRL + X\")\no.bind(\"SUPER + CTRL + X\", \"Agents\", \"miniagent\")\n{END}\n");
    }
    out
}

/// Swap Omarchy's Agents panel for MiniAgent, or put it back.
pub fn replace(on: bool) -> Result<(), String> {
    run(if on { "omarchy-plugin-disable" } else { "omarchy-plugin-enable" }, &["omarchy.agents"])?;
    let file = bindings();
    let old = fs::read_to_string(&file).unwrap_or_default();
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    fs::write(&file, rebound(&old, on)).map_err(|e| e.to_string())?;
    let _ = run("hyprctl", &["reload"]);
    // The panel was what kept usage fresh, so MiniAgent has to be running.
    if on {
        crate::sys::set_autostart(true);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn binding_round_trips() {
        let user = "o.bind(\"SUPER + B\", \"x\", \"y\")\n";
        let on = rebound(user, true);
        assert_eq!(rebound(&on, true), on);
        assert_eq!(rebound(&on, false), user);
    }

    #[test]
    fn accounts_get_a_line_each() {
        let r = json!({"id": "claude", "name": "Claude Code", "ready": true, "accounts": [
            {"id": "main", "label": "Main", "active": true, "primary": true, "limits": [{"label": "5h", "percent": 0.5, "resetsAt": ""}]},
            {"id": "work", "label": "Work", "active": false}]});
        let l = record_lines(&r, "claude", 0);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].meters.len(), 1);
        assert!(l[1].acts.iter().any(|a| a.id == "use|claude|work"));
        assert_eq!(when("1970-01-01T02:00:00+02:00"), Some(0));
    }
}
