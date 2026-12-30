//! Settings, accounts, and the instructions and skills every agent shares.
use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Account {
    pub agent: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    /// Who the Chat tab talks to: "hermes", otherwise Claude.
    #[serde(default)]
    pub chat: String,
    pub default_agent: String,
    /// Hermes only: Claude Code is hidden and never started.
    pub claude_off: bool,
    pub work_dir: String,
    /// Let agents act without asking first.
    pub unattended: bool,
    pub crash_watch: bool,
    /// Keep a record of everything said to and by the agents.
    pub audit: bool,
    pub muted: Vec<String>,
    pub custom_url: String,
    pub accounts: Vec<Account>,
    /// Account in use, per agent. Missing means the main sign-in.
    pub active: std::collections::BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Config { chat: String::new(), default_agent: String::new(), claude_off: false, work_dir: String::new(), unattended: false, crash_watch: true, audit: false,
            muted: vec![], custom_url: String::new(), accounts: vec![], active: Default::default() }
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| ".".into())
}

pub fn dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home().join(".config")).join("MiniAgent")
}

/// Accounts share the multi-account agents that take a config folder from the environment.
pub fn account_env(agent: &str) -> Option<(&'static str, &'static str)> {
    match agent {
        "claude" => Some(("CLAUDE_CONFIG_DIR", ".claude")),
        "codex" => Some(("CODEX_HOME", ".codex")),
        "grok" => Some(("GROK_HOME", ".grok")),
        _ => None,
    }
}

/// Keep names safe as folder names.
pub fn clean_name(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == ' ').take(24).collect::<String>().trim().to_string()
}

impl Config {
    pub fn load() -> Config {
        let mut c: Config = fs::read_to_string(dir().join("config.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        c.apply_claude();
        c
    }

    /// With Claude Code off, the chat and the default agent move to Hermes.
    pub fn apply_claude(&mut self) {
        if !self.claude_off {
            return;
        }
        self.chat = "hermes".into();
        if matches!(self.default_agent.split('|').next(), Some("" | "claude")) {
            self.default_agent = "hermes".into();
        }
    }

    pub fn save(&self) {
        let _ = fs::create_dir_all(dir());
        let tmp = dir().join("config.tmp");
        if fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default()).is_ok() {
            let _ = fs::rename(tmp, dir().join("config.json"));
        }
    }

    pub fn account_dir(&self, agent: &str, name: &str) -> Option<PathBuf> {
        let (_, default) = account_env(agent)?;
        Some(if name.is_empty() { home().join(default) } else { dir().join("accounts").join(agent).join(name) })
    }

    /// Environment that puts a session on the account in use.
    pub fn env_for(&self, agent: &str) -> Vec<(String, String)> {
        // Omarchy switches accounts itself.
        if crate::omarchy::present() {
            return vec![];
        }
        let name = self.active.get(agent).cloned().unwrap_or_default();
        match (account_env(agent), self.account_dir(agent, &name)) {
            (Some((var, _)), Some(d)) if !name.is_empty() => vec![(var.into(), d.to_string_lossy().into_owned())],
            _ => vec![],
        }
    }

    /// Every sign-in there is: (agent, label, folder).
    pub fn all_accounts(&self) -> Vec<(String, String, PathBuf)> {
        let mains = ["claude", "codex"].map(|a| (a.to_string(), String::new()));
        mains.into_iter().chain(self.accounts.iter().map(|a| (a.agent.clone(), a.name.clone())))
            .filter(|(a, _)| !(self.claude_off && a == "claude"))
            .filter_map(|(a, n)| {
                let d = self.account_dir(&a, &n)?;
                let label = if n.is_empty() { "Main".to_string() } else { n };
                Some((a, label, d))
            })
            .collect()
    }

    pub fn work_dir(&self) -> PathBuf {
        let w = PathBuf::from(&self.work_dir);
        if !self.work_dir.is_empty() && w.is_dir() {
            return w;
        }
        let w = home().join("Work");
        let _ = fs::create_dir_all(&w);
        w
    }
}

const BLANK: &str = "# Rules for every agent\n\n- Ask before deleting files or changing system settings.\n";
const SKILLS: [(&str, &str); 2] = [("windows-config", include_str!("../assets/skills/windows-config.md")), ("diagnose-crash", include_str!("../assets/skills/diagnose-crash.md"))];
/// Where each agent looks for its own global instructions.
const INSTRUCTION_FILES: [&str; 6] = [".claude/CLAUDE.md", ".codex/AGENTS.md", ".gemini/GEMINI.md", ".pi/agent/AGENTS.md", ".config/opencode/AGENTS.md", ".copilot/copilot-instructions.md"];
const SKILL_DIRS: [&str; 4] = [".agents/skills", ".claude/skills", ".codex/skills", ".pi/agent/skills"];

pub fn instructions(home: &Path) -> PathBuf {
    home.join(".agents/AGENTS.md")
}

/// Copy the shared instructions into each agent's file and add the skills.
/// Copies, because Windows links need developer mode. A file that differs is kept as .bak.
pub fn sync(home: &Path, extra: &[PathBuf]) -> std::io::Result<usize> {
    let src = instructions(home);
    fs::create_dir_all(src.parent().unwrap())?;
    if !src.exists() {
        let first = INSTRUCTION_FILES.iter().map(|f| home.join(f)).find(|f| f.is_file());
        match first {
            Some(f) => drop(fs::copy(f, &src)?),
            None => fs::write(&src, BLANK)?,
        }
    }
    let text = fs::read(&src)?;
    let mut targets: Vec<PathBuf> = INSTRUCTION_FILES.iter().map(|f| home.join(f)).collect();
    targets.extend(extra.iter().map(|d| d.join(if d.to_string_lossy().contains("codex") { "AGENTS.md" } else { "CLAUDE.md" })));
    let mut written = 0;
    for t in targets {
        // Only for agents that are there.
        if !t.parent().is_some_and(|p| p.is_dir()) || fs::read(&t).is_ok_and(|old| old == text) {
            continue;
        }
        if t.exists() {
            let mut bak = t.clone().into_os_string();
            bak.push(".bak");
            if !Path::new(&bak).exists() {
                fs::copy(&t, bak)?;
            }
        }
        fs::write(&t, &text)?;
        written += 1;
    }
    for d in SKILL_DIRS {
        let d = home.join(d);
        if !d.parent().is_some_and(|p| p.is_dir()) {
            continue;
        }
        for (name, body) in SKILLS {
            let f = d.join(name).join("SKILL.md");
            // Both skills are about Windows. Take back copies an older build left.
            if !cfg!(windows) {
                if fs::read_to_string(&f).is_ok_and(|old| old == body) {
                    let _ = fs::remove_file(&f);
                    let _ = fs::remove_dir(d.join(name));
                }
                continue;
            }
            // A skill of the user's own with the same name wins.
            if !f.exists() {
                fs::create_dir_all(f.parent().unwrap())?;
                fs::write(f, body)?;
            }
        }
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_keeps_a_backup_and_skips_absent_agents() {
        let h = std::env::temp_dir().join(format!("mini-sync-{}", std::process::id()));
        fs::create_dir_all(h.join(".claude")).unwrap();
        fs::create_dir_all(h.join(".agents")).unwrap();
        fs::write(instructions(&h), "shared").unwrap();
        fs::write(h.join(".claude/CLAUDE.md"), "mine").unwrap();
        assert_eq!(sync(&h, &[]).unwrap(), 1);
        assert_eq!(fs::read_to_string(h.join(".claude/CLAUDE.md.bak")).unwrap(), "mine");
        assert!(!h.join(".codex").exists());
        assert_eq!(h.join(".claude/skills/diagnose-crash/SKILL.md").exists(), cfg!(windows));
        assert_eq!(sync(&h, &[]).unwrap(), 0);
        fs::remove_dir_all(h).unwrap();
    }

    #[test]
    fn claude_off_moves_to_hermes() {
        let mut c = Config { claude_off: true, default_agent: "claude|u|m".into(), ..Default::default() };
        c.apply_claude();
        assert_eq!((c.chat.as_str(), c.default_agent.as_str()), ("hermes", "hermes"));
        assert!(c.all_accounts().iter().all(|a| a.0 != "claude"));
    }

    #[test]
    fn names_cannot_leave_the_folder() {
        assert_eq!(clean_name("..\\..\\Work"), "Work");
    }
}
