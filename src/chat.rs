//! An agent run hidden and talked to over its own protocol: Claude Code here, Hermes in `hermes.rs`.
use crate::hermes;
use serde_json::{json, Value};
use std::{fs, io::{BufRead, BufReader, Read, Write}, path::{Path, PathBuf}, process::{Child, ChildStdin, Command, Stdio}, time::SystemTime};

#[derive(Debug, PartialEq)]
pub enum Ev {
    Session(String),
    /// Hermes answered the greeting.
    Hello,
    /// Hermes has the chat open; a new one comes with its id.
    Ready(Option<String>),
    /// Something you said, replayed from a saved chat.
    User(String),
    /// A new reply bubble starts.
    Start,
    Delta(String),
    Tool(String),
    Ask { id: String, tool: String, what: String, input: Value, choices: Vec<(String, String)> },
    /// A request this app cannot handle; it must still be answered.
    Unsupported(String),
    Done(Option<String>),
    Closed(String),
}

/// One line about what a tool call will do.
pub fn describe(tool: &str, input: &Value) -> String {
    let field = ["command", "file_path", "path", "url", "pattern", "query", "description"].iter().find_map(|k| input[*k].as_str());
    match field {
        Some(f) => format!("{tool}: {f}"),
        None => tool.to_string(),
    }
}

pub fn parse(line: &str) -> Vec<Ev> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return vec![] };
    // Subagents' chatter stays out of the conversation.
    let sub = v["parent_tool_use_id"].is_string();
    match v["type"].as_str().unwrap_or_default() {
        "system" if v["subtype"] == "init" => v["session_id"].as_str().map(|s| Ev::Session(s.into())).into_iter().collect(),
        "stream_event" if !sub => {
            let e = &v["event"];
            match e["type"].as_str().unwrap_or_default() {
                "content_block_start" if e["content_block"]["type"] == "text" => vec![Ev::Start],
                "content_block_delta" => e["delta"]["text"].as_str().map(|t| Ev::Delta(t.into())).into_iter().collect(),
                _ => vec![],
            }
        }
        "assistant" if !sub => v["message"]["content"].as_array().into_iter().flatten()
            .filter(|b| b["type"] == "tool_use")
            .map(|b| Ev::Tool(describe(b["name"].as_str().unwrap_or("tool"), &b["input"])))
            .collect(),
        "control_request" => {
            let id = v["request_id"].as_str().unwrap_or_default().to_string();
            let r = &v["request"];
            if r["subtype"] != "can_use_tool" {
                return vec![Ev::Unsupported(id)];
            }
            let tool = r["tool_name"].as_str().unwrap_or("tool").to_string();
            let choices = vec![("deny".into(), "Deny".into()), ("allow".into(), "Allow".into())];
            vec![Ev::Ask { id, what: describe(&tool, &r["input"]), tool, input: r["input"].clone(), choices }]
        }
        "result" => vec![Ev::Done((v["is_error"] == true).then(|| v["result"].as_str().unwrap_or("Claude Code stopped with an error.").to_string()))],
        _ => vec![],
    }
}

pub fn user(text: &str) -> Value {
    json!({"type": "user", "message": {"role": "user", "content": text}})
}

fn answer(id: &str, response: Value) -> Value {
    json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": response}})
}

pub fn allow(id: &str, input: &Value) -> Value {
    answer(id, json!({"behavior": "allow", "updatedInput": input}))
}

pub fn deny(id: &str, why: &str) -> Value {
    answer(id, json!({"behavior": "deny", "message": why}))
}

pub fn refuse(id: &str) -> Value {
    json!({"type": "control_response", "response": {"subtype": "error", "request_id": id, "error": "not supported"}})
}

pub fn interrupt() -> Value {
    json!({"type": "control_request", "request_id": "stop", "request": {"subtype": "interrupt"}})
}

/// The real program, not the npm script shim.
fn program() -> PathBuf {
    if cfg!(windows) {
        let spots = [
            ("APPDATA", "npm/node_modules/@anthropic-ai/claude-code/bin/claude.exe"),
            ("USERPROFILE", ".local/bin/claude.exe"),
        ];
        for (var, rest) in spots {
            if let Some(p) = std::env::var_os(var).map(|d| Path::new(&d).join(rest)).filter(|p| p.is_file()) {
                return p;
            }
        }
    }
    "claude".into()
}

pub fn hide(_c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _c.creation_flags(0x0800_0000); // no console window
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Claude,
    Hermes,
}

pub struct Session {
    pub kind: Kind,
    child: Child,
    stdin: ChildStdin,
    /// Hermes only: what to open, the open chat, a message waiting for it, the next request id.
    dir: PathBuf,
    resume: Option<String>,
    open: Option<String>,
    waiting: Option<String>,
    next: u64,
}

impl Session {
    pub fn start(kind: Kind, dir: &Path, env: &[(String, String)], resume: Option<&str>, unattended: bool, events: impl Fn(Ev) + Send + 'static) -> Result<Session, String> {
        let (mut c, name) = match kind {
            Kind::Claude => {
                let mut c = Command::new(program());
                c.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--permission-prompt-tool", "stdio"]);
                if let Some(id) = resume {
                    c.args(["--resume", id]);
                }
                if unattended {
                    c.args(["--permission-mode", "auto"]);
                }
                (c, "Claude Code")
            }
            Kind::Hermes => (hermes::command(unattended), "Hermes"),
        };
        c.current_dir(dir).envs(env.iter().cloned()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        hide(&mut c);
        let mut child = c.spawn().map_err(|e| format!("Could not start {name} ({e}). Install it on the Agents tab."))?;
        let (stdin, stdout, mut stderr) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let errors = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
            s.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")
        });
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                crate::audit::note(name, "received", &line);
                let parsed = match kind {
                    Kind::Claude => parse(&line),
                    Kind::Hermes => hermes::parse(&line),
                };
                parsed.into_iter().for_each(&events);
            }
            events(Ev::Closed(errors.join().unwrap_or_default()));
        });
        let mut s = Session { kind, child, stdin, dir: dir.into(), resume: resume.map(str::to_string), open: None, waiting: None, next: 10 };
        match kind {
            Kind::Claude => s.send(&json!({"type": "control_request", "request_id": "init", "request": {"subtype": "initialize"}})),
            Kind::Hermes => s.send(&hermes::hello()),
        }
        Ok(s)
    }

    pub fn say(&mut self, text: &str) {
        match (self.kind, self.open.clone()) {
            (Kind::Claude, _) => self.send(&user(text)),
            (Kind::Hermes, Some(id)) => {
                let v = hermes::prompt(self.next, &id, text);
                self.next += 1;
                self.send(&v);
            }
            (Kind::Hermes, None) => self.waiting = Some(text.into()),
        }
    }

    pub fn hello(&mut self) {
        let v = hermes::open(&self.dir, self.resume.as_deref());
        self.send(&v);
    }

    /// Hermes has the chat open: returns its id and sends anything waiting.
    pub fn ready(&mut self, new: Option<String>) -> Option<String> {
        self.open = new.or_else(|| self.resume.clone());
        if let Some(text) = self.waiting.take() {
            self.say(&text);
        }
        self.open.clone()
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Answer a question with one of its choices, or dismiss it.
    pub fn answer(&mut self, id: &str, input: &Value, choice: Option<&str>) {
        let v = match self.kind {
            Kind::Hermes => hermes::answer(id, choice),
            Kind::Claude if choice == Some("allow") => allow(id, input),
            Kind::Claude => deny(id, "The user said no."),
        };
        self.send(&v);
    }

    pub fn refuse(&mut self, id: &str) {
        let v = match self.kind {
            Kind::Claude => refuse(id),
            Kind::Hermes => hermes::refuse(id),
        };
        self.send(&v);
    }

    pub fn stop(&mut self) {
        match (self.kind, self.open.clone()) {
            (Kind::Claude, _) => self.send(&interrupt()),
            (Kind::Hermes, Some(id)) => self.send(&hermes::cancel(&id)),
            (Kind::Hermes, None) => self.waiting = None,
        }
    }

    pub fn send(&mut self, v: &Value) {
        let name = if self.kind == Kind::Hermes { "Hermes" } else { "Claude Code" };
        crate::audit::note(name, "sent", &v.to_string());
        let _ = writeln!(self.stdin, "{v}").and_then(|_| self.stdin.flush());
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Claude Code's folder of saved chats for a working folder.
pub fn project_dir(config: &Path, cwd: &Path) -> PathBuf {
    let name: String = cwd.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    config.join("projects").join(name)
}

/// What was typed and what was said, from a saved chat.
pub fn transcript(file: &Path) -> Vec<(i32, String)> {
    let Ok(f) = fs::File::open(file) else { return vec![] };
    let mut out = Vec::new();
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if v["isMeta"] == true || v["isSidechain"] == true {
            continue;
        }
        let kind = match v["type"].as_str() {
            Some("user") => 0,
            Some("assistant") => 1,
            _ => continue,
        };
        let content = &v["message"]["content"];
        if let Some(t) = content.as_str() {
            // Skip the CLI's own tagged notes.
            if !t.starts_with('<') {
                out.push((kind, t.to_string()));
            }
        }
        for b in content.as_array().into_iter().flatten() {
            match b["type"].as_str() {
                Some("text") => out.push((kind, b["text"].as_str().unwrap_or_default().to_string())),
                Some("tool_use") => out.push((2, describe(b["name"].as_str().unwrap_or("tool"), &b["input"]))),
                _ => {}
            }
        }
    }
    out
}

/// The first thing typed, reading no further than that.
fn first_said(file: &Path) -> Option<String> {
    let lines = BufReader::new(fs::File::open(file).ok()?).lines().map_while(Result::ok);
    lines.take(200).filter_map(|l| serde_json::from_str::<Value>(&l).ok())
        .filter(|v| v["type"] == "user" && v["isMeta"] != true && v["isSidechain"] != true)
        .find_map(|v| {
            let c = &v["message"]["content"];
            c.as_str().or_else(|| c.as_array()?.iter().find_map(|b| b["text"].as_str())).filter(|t| !t.starts_with('<')).map(str::to_string)
        })
}

/// Remove a saved chat for good.
pub fn delete(config: &Path, cwd: &Path, id: &str) -> Result<(), String> {
    // The id names a file, so it must not wander elsewhere.
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("That chat has an unexpected name.".into());
    }
    let dir = project_dir(config, cwd);
    fs::remove_file(dir.join(format!("{id}.jsonl"))).map_err(|e| format!("Could not delete the chat ({e})."))?;
    // Claude Code keeps extra files for some chats beside it.
    let _ = fs::remove_dir_all(dir.join(id));
    Ok(())
}

/// Past chats in this folder, newest first: (id, title).
pub fn history(config: &Path, cwd: &Path) -> Vec<(String, String)> {
    let Ok(rd) = fs::read_dir(project_dir(config, cwd)) else { return vec![] };
    let mut files: Vec<(SystemTime, PathBuf)> = rd.flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.into_iter().take(30).filter_map(|(_, p)| {
        let title = first_said(&p)?;
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
        Some((p.file_stem()?.to_string_lossy().into_owned(), title))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_stream() {
        assert_eq!(parse(r#"{"type":"system","subtype":"init","session_id":"s1"}"#), [Ev::Session("s1".into())]);
        assert_eq!(parse(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hi"}}}"#), [Ev::Delta("hi".into())]);
        assert_eq!(parse(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"x"},{"type":"tool_use","name":"Bash","input":{"command":"dir"}}]}}"#), [Ev::Tool("Bash: dir".into())]);
        assert!(matches!(&parse(r#"{"type":"control_request","request_id":"r","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"a"}}}"#)[..], [Ev::Ask { what, .. }] if what == "Write: a"));
        assert_eq!(parse(r#"{"type":"result","is_error":false,"result":"ok"}"#), [Ev::Done(None)]);
        assert!(parse("not json").is_empty());
    }

    #[test]
    fn deletes_only_the_named_chat() {
        let base = std::env::temp_dir().join(format!("mini-del-{}", std::process::id()));
        let dir = project_dir(&base, Path::new("w"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.jsonl"), "").unwrap();
        fs::write(dir.join("b.jsonl"), "").unwrap();
        assert!(delete(&base, Path::new("w"), "../b").is_err());
        delete(&base, Path::new("w"), "a").unwrap();
        assert!(!dir.join("a.jsonl").exists() && dir.join("b.jsonl").exists());
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn folder_names_match_claude_code() {
        assert!(project_dir(Path::new("c"), Path::new(r"C:\Users\Asi\Work")).ends_with("C--Users-Asi-Work"));
    }
}
