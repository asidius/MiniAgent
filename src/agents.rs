//! The agent catalog and how each one is started.

pub struct Agent {
    pub id: &'static str,
    pub name: &'static str,
    pub cmd: &'static str,
    /// npm package, or empty when the vendor has its own installer.
    pub npm: &'static str,
    pub url: &'static str,
    /// Flags that skip permission prompts. Used only when the user turns that on.
    pub auto: &'static [&'static str],
}

macro_rules! a {
    ($id:literal, $name:literal, $cmd:literal, $npm:literal, $url:literal, [$($f:literal),*]) => {
        Agent { id: $id, name: $name, cmd: $cmd, npm: $npm, url: $url, auto: &[$($f),*] }
    };
}

pub const AGENTS: &[Agent] = &[
    a!("claude", "Claude Code", "claude", "@anthropic-ai/claude-code", "https://code.claude.com/docs/en/overview", ["--permission-mode", "auto"]),
    a!("codex", "OpenAI Codex", "codex", "@openai/codex", "https://github.com/openai/codex", ["--approve-for-me"]),
    a!("opencode", "OpenCode", "opencode", "opencode-ai", "https://opencode.ai", ["--auto"]),
    a!("gemini", "Gemini CLI", "gemini", "@google/gemini-cli", "https://github.com/google-gemini/gemini-cli", ["--yolo"]),
    a!("copilot", "GitHub Copilot", "copilot", "@github/copilot", "https://github.com/github/copilot-cli", ["--allow-all"]),
    a!("grok", "Grok Build", "grok", "@xai-official/grok", "https://x.ai/build", ["--permission-mode", "bypassPermissions"]),
    a!("crush", "Crush", "crush", "@charmland/crush", "https://github.com/charmbracelet/crush", ["--yolo"]),
    a!("pi", "Pi", "pi", "@earendil-works/pi-coding-agent", "https://github.com/badlogic/pi-mono", []),
    a!("omp", "Oh My Pi", "omp", "@oh-my-pi/pi-coding-agent", "https://github.com/can1357/oh-my-pi", ["--auto-approve"]),
    a!("qwen", "Qwen Code", "qwen", "@qwen-code/qwen-code", "https://github.com/QwenLM/qwen-code", ["--yolo"]),
    a!("kimi", "Kimi Code", "kimi", "@moonshot-ai/kimi-code", "https://www.kimi.com/code/docs/en/", ["--yolo"]),
    a!("kilo", "Kilo", "kilo", "@kilocode/cli", "https://kilo.ai", ["--auto"]),
    a!("amp", "Amp", "amp", "@ampcode/cli", "https://ampcode.com", ["--dangerously-allow-all"]),
    a!("mcode", "MiniMax Code", "mcode", "@minimax-ai/code", "https://github.com/MiniMax-AI/minimax-code", []),
    a!("dsh", "DeepSeek Harness", "dsh", "@deepseek-ai/dsh", "https://github.com/deepseek-ai/deepseek-harness", []),
    a!("freebuff", "Freebuff", "freebuff", "freebuff", "https://freebuff.com", []),
    a!("openclaw", "OpenClaw", "openclaw", "openclaw", "https://openclaw.ai", []),
    a!("cursor", "Cursor CLI", "cursor-agent", "", "https://cursor.com/cli", ["--yolo"]),
    a!("agy", "Antigravity CLI", "agy", "", "https://github.com/google-antigravity/antigravity-cli", ["--dangerously-skip-permissions"]),
    a!("devin", "Devin CLI", "devin", "", "https://devin.ai/cli", ["--permission-mode", "dangerous"]),
    a!("muse", "Muse Code", "muse", "", "https://dev.meta.ai", ["--approval-mode", "never"]),
    a!("hermes", "Hermes", "hermes", "", "https://hermes-agent.nousresearch.com", ["--yolo"]),
    a!("ori", "Ori", "ori", "", "https://openrouter.ai/docs/guides/ori/harness", []),
];

pub fn find(id: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|a| a.id == id)
}

/// Is the command on PATH (or in npm's global folder, which a running app may not see yet)?
pub fn installed(cmd: &str) -> bool {
    let mut dirs: Vec<_> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(a) = std::env::var_os("APPDATA") {
        dirs.push(std::path::Path::new(&a).join("npm"));
    }
    if let Some(h) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        dirs.push(std::path::Path::new(&h).join(".local/bin"));
    }
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(std::path::Path::new(&l).join("hermes/bin"));
    }
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".ps1", ".bat"] } else { &[""] };
    dirs.iter().any(|d| exts.iter().any(|e| d.join(format!("{cmd}{e}")).is_file()))
}

/// Arguments that seed a session with a prompt.
pub fn prompt_args(id: &str, prompt: &str) -> Vec<String> {
    let p = prompt.to_string();
    match id {
        "claude" | "codex" | "grok" | "muse" | "devin" | "mcode" => vec!["--".into(), p],
        "opencode" | "kilo" => vec![format!("--prompt={p}")],
        "gemini" | "qwen" | "agy" => vec![format!("--prompt-interactive={p}")],
        "copilot" => vec!["--interactive".into(), p],
        "pi" | "omp" => vec![p],
        "cursor" => vec!["agent".into(), "--".into(), p],
        "crush" => vec!["run".into(), p],
        "kimi" => vec!["--prompt".into(), p],
        _ => vec![],
    }
}

/// A PowerShell single-quoted literal. PowerShell treats curly single quotes as quotes too.
fn literal(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        match c {
            '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}' => {
                out.push(c);
                out.push(c);
            }
            '\r' | '\n' => out.push(' '),
            _ => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// An argument for a program, in the shell the terminal runs.
pub fn quote(s: &str) -> String {
    if cfg!(windows) { ps_quote(s) } else { sh_quote(s) }
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// An argument for a program. Windows PowerShell drops embedded double quotes, so they become single.
pub fn ps_quote(s: &str) -> String {
    literal(&s.replace('"', "'"))
}

/// Rebuild PATH in the new terminal. It inherits MiniAgent's, which is stale after an install.
pub const PATH_FIX: &str = r#"$env:Path = (@([Environment]::GetEnvironmentVariable('Path','Machine'), [Environment]::GetEnvironmentVariable('Path','User'), $env:Path, "$env:APPDATA\npm", "$env:USERPROFILE\.local\bin") -join ';')"#;

/// Where installers put commands, which a running app may not see yet.
pub const SH_PATH: &str = r#"export PATH="$HOME/.local/bin:$PATH""#;

/// The script that runs an agent: PowerShell on Windows, bash elsewhere.
pub fn script(env: &[(String, String)], cmd: &str, args: &[String]) -> String {
    if cfg!(windows) { ps_script(env, cmd, args) } else { sh_script(env, cmd, args) }
}

fn sh_script(env: &[(String, String)], cmd: &str, args: &[String]) -> String {
    let mut s = format!("{SH_PATH}\n");
    for (k, v) in env {
        s += &format!("export {k}={}\n", sh_quote(v));
    }
    s += &sh_quote(cmd);
    for a in args {
        s += " ";
        s += &sh_quote(a);
    }
    s
}

fn ps_script(env: &[(String, String)], cmd: &str, args: &[String]) -> String {
    let mut s = format!("{PATH_FIX}\n");
    for (k, v) in env {
        s += &format!("$env:{k}={}\n", literal(v));
    }
    s += &format!("& {}", ps_quote(cmd));
    for a in args {
        s += " ";
        s += &ps_quote(a);
    }
    s
}

pub fn encode(script: &str) -> String {
    use base64::Engine;
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(utf16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_cannot_escape() {
        assert_eq!(ps_quote("a'; rm x\nb\u{2019}"), "'a''; rm x b\u{2019}\u{2019}'");
        assert_eq!(ps_quote("say \"hi\""), "'say ''hi'''");
    }

    #[test]
    fn env_keeps_json_quotes() {
        let s = ps_script(&[("X".into(), "{\"a\":1}".into())], "claude", &[]);
        assert_eq!(s, format!("{PATH_FIX}\n$env:X='{{\"a\":1}}'\n& 'claude'"));
    }

    #[test]
    fn bash_quoting_cannot_escape() {
        assert_eq!(sh_quote("a'; rm x $(y)"), r"'a'\''; rm x $(y)'");
    }

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = AGENTS.iter().map(|a| a.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), AGENTS.len());
    }
}
