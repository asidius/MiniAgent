//! Hermes run hidden and talked to over its protocol (see `hermes.rs`).
use crate::hermes;
use serde_json::Value;
use std::{io::{BufRead, BufReader, Read, Write}, path::{Path, PathBuf}, process::{Child, ChildStdin, Command, Stdio}};

#[derive(Debug, PartialEq)]
pub enum Ev {
    /// Hermes answered the greeting.
    Hello,
    /// Hermes has the chat open; a new one comes with its id.
    Ready(Option<String>),
    /// Something you said, replayed from a saved chat.
    User(String),
    Delta(String),
    Tool(String),
    Ask { id: String, what: String, choices: Vec<(String, String)> },
    /// A request this app cannot handle; it must still be answered.
    Unsupported(String),
    Done(Option<String>),
    Closed(String),
}

pub fn hide(_c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _c.creation_flags(0x0800_0000); // no console window
    }
}

pub struct Session {
    child: Child,
    stdin: ChildStdin,
    /// What to open, the open chat, a message waiting for it, the next request id.
    dir: PathBuf,
    resume: Option<String>,
    open: Option<String>,
    waiting: Option<String>,
    next: u64,
}

impl Session {
    pub fn start(dir: &Path, resume: Option<&str>, events: impl Fn(Ev) + Send + 'static) -> Result<Session, String> {
        let mut c = crate::sandbox::hermes(&["acp"], dir, None)?;
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(|e| format!("Could not start Hermes ({e}). See Settings, Hermes."))?;
        let (stdin, stdout, stderr) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let errors = std::thread::spawn(move || {
            // Only the last lines are kept, however much Hermes prints.
            let mut last = std::collections::VecDeque::new();
            let mut reader = BufReader::new(stderr);
            let mut line = Vec::new();
            while reader.by_ref().take(4096).read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                last.push_back(String::from_utf8_lossy(&line).trim_end().to_string());
                if last.len() > 3 {
                    last.pop_front();
                }
                line.clear();
            }
            Vec::from(last).join("\n")
        });
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                crate::audit::note("Hermes", "received", &line);
                hermes::parse(&line).into_iter().for_each(&events);
            }
            events(Ev::Closed(errors.join().unwrap_or_default()));
        });
        let mut s = Session { child, stdin, dir: dir.into(), resume: resume.map(str::to_string), open: None, waiting: None, next: 10 };
        s.send(&hermes::hello());
        Ok(s)
    }

    pub fn say(&mut self, text: &str) {
        match self.open.clone() {
            Some(id) => {
                let v = hermes::prompt(self.next, &id, text);
                self.next += 1;
                self.send(&v);
            }
            None => self.waiting = Some(text.into()),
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
    pub fn answer(&mut self, id: &str, choice: Option<&str>) {
        self.send(&hermes::answer(id, choice));
    }

    pub fn refuse(&mut self, id: &str) {
        self.send(&hermes::refuse(id));
    }

    pub fn stop(&mut self) {
        match self.open.clone() {
            Some(id) => self.send(&hermes::cancel(&id)),
            None => self.waiting = None,
        }
    }

    pub fn send(&mut self, v: &Value) {
        crate::audit::note("Hermes", "sent", &v.to_string());
        let _ = writeln!(self.stdin, "{v}").and_then(|_| self.stdin.flush());
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
