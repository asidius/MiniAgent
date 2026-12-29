//! Hermes run hidden as `hermes acp`: JSON-RPC 2.0, one message per line.
use crate::chat::Ev;
use serde_json::{json, Value};
use std::{io::{BufRead, BufReader, Write}, path::{Path, PathBuf}, process::{Command, Stdio}};

const HELLO: u64 = 1;
const OPEN: u64 = 2;
const LIST: u64 = 3;

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

pub fn hello() -> Value {
    request(HELLO, "initialize", json!({"protocolVersion": 1, "clientCapabilities": {}}))
}

pub fn open(dir: &Path, resume: Option<&str>) -> Value {
    let mut p = json!({"cwd": dir.to_string_lossy(), "mcpServers": []});
    match resume {
        Some(id) => {
            p["sessionId"] = id.into();
            request(OPEN, "session/load", p)
        }
        None => request(OPEN, "session/new", p),
    }
}

pub fn prompt(id: u64, session: &str, text: &str) -> Value {
    request(id, "session/prompt", json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]}))
}

pub fn cancel(session: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}})
}

/// `id` is the request's id as JSON text; `option` None dismisses it.
pub fn answer(id: &str, option: Option<&str>) -> Value {
    let outcome = match option {
        Some(o) => json!({"outcome": "selected", "optionId": o}),
        None => json!({"outcome": "cancelled"}),
    };
    json!({"jsonrpc": "2.0", "id": serde_json::from_str::<Value>(id).unwrap_or(Value::Null), "result": {"outcome": outcome}})
}

pub fn refuse(id: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": serde_json::from_str::<Value>(id).unwrap_or(Value::Null), "error": {"code": -32601, "message": "not supported"}})
}

fn error_text(e: &Value) -> String {
    let message = e["message"].as_str().unwrap_or("Hermes reported an error.");
    match e["data"].as_str().or_else(|| e["data"]["details"].as_str()) {
        Some(d) => format!("{message}: {d}"),
        None => message.to_string(),
    }
}

pub fn parse(line: &str) -> Vec<Ev> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return vec![] };
    let params = &v["params"];
    match v["method"].as_str() {
        Some("session/update") => {
            let u = &params["update"];
            let text = || u["content"]["text"].as_str().map(str::to_string);
            match u["sessionUpdate"].as_str().unwrap_or_default() {
                "agent_message_chunk" => text().map(Ev::Delta).into_iter().collect(),
                "user_message_chunk" => text().map(Ev::User).into_iter().collect(),
                "tool_call" => vec![Ev::Tool(u["title"].as_str().unwrap_or("Using a tool").to_string())],
                _ => vec![],
            }
        }
        Some("session/request_permission") => {
            let call = &params["toolCall"];
            let mut what = call["title"].as_str().unwrap_or("Hermes wants to do something").to_string();
            // Show all of what is being approved.
            if let Some(c) = call["rawInput"]["command"].as_str() {
                if !what.contains(c) {
                    what = format!("{what}\n{c}");
                }
            }
            let choices = params["options"].as_array().into_iter().flatten()
                .filter_map(|o| Some((o["optionId"].as_str()?.to_string(), o["name"].as_str()?.to_string())))
                .collect();
            vec![Ev::Ask { id: v["id"].to_string(), tool: String::new(), what, input: Value::Null, choices }]
        }
        Some(_) if !v["id"].is_null() => vec![Ev::Unsupported(v["id"].to_string())],
        Some(_) => vec![],
        None => {
            let error = v.get("error").filter(|e| !e.is_null());
            match (v["id"].as_u64(), error) {
                (Some(_), Some(e)) => vec![Ev::Done(Some(error_text(e)))],
                (Some(HELLO), None) => vec![Ev::Hello],
                (Some(OPEN), None) => vec![Ev::Ready(v["result"]["sessionId"].as_str().map(str::to_string))],
                (Some(_), None) => vec![Ev::Done(None)],
                _ => vec![],
            }
        }
    }
}

/// Where the Windows installer puts the command, since this app's PATH may be old.
pub fn program() -> PathBuf {
    let home = std::env::var_os("HERMES_HOME").map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|l| Path::new(&l).join("hermes")));
    if let Some(home) = home {
        // The second spot is where older installs kept it.
        for rest in ["bin/hermes.exe", "bin/hermes.cmd", "hermes-agent/venv/Scripts/hermes.exe"] {
            let p = home.join(rest);
            if p.is_file() {
                return p;
            }
        }
    }
    "hermes".into()
}

pub fn command(unattended: bool) -> Command {
    let mut c = Command::new(program());
    c.arg("acp");
    if unattended {
        c.arg("--yolo");
    }
    c
}

/// Past chats for a folder, newest first: (id, title). Asks a short-lived Hermes.
pub fn history(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let mut c = command(false);
    c.current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    crate::chat::hide(&mut c);
    let mut child = c.spawn().map_err(|e| format!("Could not start Hermes ({e})."))?;
    let (mut stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let _ = writeln!(stdin, "{}", hello());
    let mut out = Err("Hermes closed without answering.".to_string());
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if v["id"] == HELLO {
            let _ = writeln!(stdin, "{}", request(LIST, "session/list", json!({"cwd": dir.to_string_lossy()})));
        } else if v["id"] == LIST {
            out = match v.get("error") {
                Some(e) => Err(error_text(e)),
                None => Ok(past(&v["result"])),
            };
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    out
}

pub fn delete(id: &str) -> Result<(), String> {
    if id.starts_with('-') {
        return Err("That chat has an unexpected name.".into());
    }
    let mut c = Command::new(program());
    c.args(["sessions", "delete", id, "--yes"]).stdin(Stdio::null());
    crate::chat::hide(&mut c);
    match c.output() {
        Ok(o) if o.status.success() => Ok(()),
        _ => Err("Hermes could not delete that chat.".into()),
    }
}

/// Run `hermes gateway <verb>` hidden and return what it printed.
pub fn gateway(verb: &str) -> String {
    // A file rather than a pipe: a gateway it starts would hold a pipe open for good.
    // In the app's own folder: a name in /tmp is shared by every user of the PC.
    let log = crate::config::dir().join("gateway.txt");
    let run = || -> std::io::Result<()> {
        std::fs::create_dir_all(crate::config::dir())?;
        let out = std::fs::File::create(&log)?;
        let mut c = Command::new(program());
        c.args(["gateway", verb]).env("PYTHONIOENCODING", "utf-8").env("NO_COLOR", "1")
            .stdin(Stdio::null()).stderr(out.try_clone()?).stdout(out);
        crate::chat::hide(&mut c);
        c.status().map(|_| ())
    };
    match run() {
        Ok(()) => tail(&std::fs::read_to_string(&log).unwrap_or_default()),
        Err(e) => format!("Could not run Hermes ({e}). Install it on the Agents tab."),
    }
}

/// A command Hermes runs itself when you send /name from Telegram or another channel.
fn hermes(args: &[&str]) -> Result<String, String> {
    let mut c = Command::new(program());
    c.args(args).env("PYTHONIOENCODING", "utf-8").env("NO_COLOR", "1").stdin(Stdio::null());
    crate::chat::hide(&mut c);
    match c.output() {
        Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(o) => Err(tail(&String::from_utf8_lossy(if o.stderr.is_empty() { &o.stdout } else { &o.stderr }))),
        Err(e) => Err(format!("Could not run Hermes ({e}). Install it on the Agents tab.")),
    }
}

/// (name, command) of every phone command. None set up is an empty list.
pub fn phone_commands() -> Vec<(String, String)> {
    hermes(&["config", "get", "quick_commands", "--json"]).map(|t| commands_in(&t)).unwrap_or_default()
}

fn commands_in(text: &str) -> Vec<(String, String)> {
    let v: Value = text.find('{').and_then(|i| serde_json::from_str(&text[i..]).ok()).unwrap_or(Value::Null);
    v.as_object().into_iter().flatten()
        .filter_map(|(name, c)| Some((name.clone(), c["command"].as_str().or_else(|| c["target"].as_str())?.to_string())))
        .collect()
}

/// A name Telegram accepts, without the slash.
pub fn command_name(name: &str) -> Option<String> {
    let n = name.trim().trim_start_matches('/').to_lowercase();
    (!n.is_empty() && n.len() <= 32 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then_some(n)
}

pub fn add_command(name: &str, command: &str) -> Result<(), String> {
    let name = command_name(name).ok_or("Use letters, numbers or _ for the name.")?;
    let command = command.trim();
    if command.is_empty() || command.starts_with('-') {
        return Err("Type the command to run.".into());
    }
    let key = format!("quick_commands.{name}");
    hermes(&["config", "set", &format!("{key}.type"), "exec"])?;
    hermes(&["config", "set", &format!("{key}.command"), command]).map(|_| ())
}

pub fn remove_command(name: &str) -> Result<(), String> {
    let name = command_name(name).ok_or("That command has an unexpected name.")?;
    hermes(&["config", "unset", &format!("quick_commands.{name}")]).map(|_| ())
}

/// /shutdown with a minute's grace, and /cancel to stop it.
pub fn add_power_commands() -> Result<(), String> {
    let (off, stop) = if cfg!(windows) { ("shutdown /s /t 60", "shutdown /a") } else { ("shutdown +1", "shutdown -c") };
    add_command("shutdown", off)?;
    add_command("cancel", stop)
}

/// The last lines, without colour codes.
fn tail(text: &str) -> String {
    let mut plain = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            chars.by_ref().find(|c| c.is_ascii_alphabetic());
        } else {
            plain.push(c);
        }
    }
    let lines: Vec<_> = plain.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() {
        return "Done.".into();
    }
    lines[lines.len().saturating_sub(10)..].join("\n")
}

fn past(result: &Value) -> Vec<(String, String)> {
    result["sessions"].as_array().into_iter().flatten().filter_map(|s| {
        let id = s["sessionId"].as_str()?;
        Some((id.to_string(), s["title"].as_str().unwrap_or("Untitled chat").chars().take(60).collect()))
    }).take(30).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_output() {
        assert_eq!(tail("\x1b[32mrunning\x1b[0m\n\n"), "running");
        assert_eq!(tail(""), "Done.");
    }

    #[test]
    fn reads_phone_commands() {
        assert_eq!(commands_in(r#"{"cancel":{"type":"exec","command":"shutdown -c"}}"#), [("cancel".to_string(), "shutdown -c".to_string())]);
        assert!(commands_in("").is_empty());
        assert_eq!(command_name("/Shut_down").as_deref(), Some("shut_down"));
        assert!(command_name("a.b").is_none() && command_name("-x").is_none());
    }

    #[test]
    fn reads_acp() {
        assert_eq!(parse(r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"h1"}}"#), [Ev::Ready(Some("h1".into()))]);
        assert_eq!(parse(r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"yo"}}}}"#), [Ev::Delta("yo".into())]);
        let ask = parse(r#"{"jsonrpc":"2.0","id":7,"method":"session/request_permission","params":{"toolCall":{"title":"rm x"},"options":[{"optionId":"deny","name":"Deny","kind":"reject_once"}]}}"#);
        assert!(matches!(&ask[..], [Ev::Ask { id, choices, .. }] if id == "7" && choices[0].0 == "deny"));
        assert_eq!(answer("7", Some("deny"))["id"], 7);
        assert_eq!(parse(r#"{"jsonrpc":"2.0","id":10,"result":{"stopReason":"end_turn"}}"#), [Ev::Done(None)]);
        assert_eq!(parse(r#"{"jsonrpc":"2.0","id":10,"error":{"code":-1,"message":"no model"}}"#), [Ev::Done(Some("no model".into()))]);
    }
}
