//! First run: install Hermes, lock it down, sign in. And taking it all out again.
use crate::{config, omarchy, sandbox, shell};

/// Is the Hermes command there?
pub fn installed() -> bool {
    let name = crate::hermes::program();
    if name.is_file() {
        return true;
    }
    let names: &[&str] = if cfg!(windows) { &["hermes.exe", "hermes.cmd"] } else { &["hermes"] };
    let mut dirs = vec![config::home().join(".local/bin")];
    dirs.extend(std::env::var_os("PATH").iter().flat_map(std::env::split_paths));
    dirs.iter().any(|d| names.iter().any(|n| d.join(n).is_file()))
}

fn has_credential(auth_json: &str, env: &str, oauth: bool) -> bool {
    oauth
        || env.lines().any(|l| ["ANTHROPIC_API_KEY=", "ANTHROPIC_TOKEN=", "CLAUDE_CODE_OAUTH_TOKEN="].iter().any(|k| l.strip_prefix(k).is_some_and(|v| !v.trim().is_empty())))
        || serde_json::from_str::<serde_json::Value>(auth_json).is_ok_and(|v| v["credential_pool"]["anthropic"].as_array().is_some_and(|a| !a.is_empty()))
}

/// Has Hermes a Claude sign-in or key? Only looks for one; never reads it out.
pub fn signed_in() -> bool {
    let home = if cfg!(windows) && std::env::var_os("HERMES_HOME").is_none() {
        std::env::var_os("LOCALAPPDATA").map(|l| std::path::PathBuf::from(l).join("hermes")).unwrap_or_else(sandbox::hermes_home)
    } else {
        sandbox::hermes_home()
    };
    let read = |n: &str| std::fs::read_to_string(home.join(n)).unwrap_or_default();
    has_credential(&read("auth.json"), &read(".env"), home.join(".anthropic_oauth.json").is_file())
}

/// One terminal line for whatever is still missing, stopping at the first failure.
pub fn script() -> Result<String, String> {
    let (install, lock) = (sandbox::install_script(), sandbox::lock_script()?);
    let (installed, locked, signed) = (installed(), sandbox::locked(), signed_in());
    Ok(if cfg!(windows) {
        let mut s = String::from("$ErrorActionPreference = 'Stop'\n");
        if !installed {
            s += &format!("{install}\n");
        }
        if !locked {
            s += &format!("{lock}\n");
        }
        if !signed {
            s += &format!("{}\n$env:HERMES_MANAGED_DIR = {}\nhermes model\n", shell::PATH_FIX, shell::quote(&sandbox::managed_dir().to_string_lossy()));
        }
        s
    } else {
        let mut steps = vec!["set -o pipefail".to_string()];
        if !installed {
            steps.push(format!("{{ echo 'Step: installing Hermes'; {install}\n}}"));
        }
        if !locked {
            steps.push(format!("{{ echo 'Step: lock down (your password)'; {lock}\n}}"));
        }
        if !signed {
            steps.push("{ echo 'Step: sign in. Pick Anthropic.'; export PATH=\"$HOME/.local/bin:$PATH\"; hermes model; }".into());
        }
        format!("{} && echo 'Setup finished. Go back to MiniAgent.' || echo 'Setup stopped. Press Continue setup to retry.'", steps.join(" && "))
    })
}

/// Remove Hermes, its data, the rules and MiniAgent. Asks in the terminal first.
pub fn uninstall_script() -> Result<String, String> {
    const ASK: &str = "Remove MiniAgent, Hermes, its sign-in, keys and chats? Your work folder stays. Type YES";
    Ok(if cfg!(windows) {
        let rules = shell::ps_quote(&sandbox::managed_dir().to_string_lossy());
        let admin = shell::encode(&format!("Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path {rules} 'config.yaml'), (Join-Path {rules} '.env')\n[Environment]::SetEnvironmentVariable('HERMES_MANAGED_DIR', $null, 'Machine')"));
        format!(
            "{fix}\nif ((Read-Host '{ASK}') -ceq 'YES') {{\n  taskkill /IM MiniAgent.exe /F 2>$null\n  if (Get-Command hermes -ErrorAction SilentlyContinue) {{ hermes uninstall --full --yes }}\n  Start-Process powershell -Verb RunAs -Wait -ArgumentList '-NoProfile','-EncodedCommand','{admin}'\n  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue \"$env:APPDATA\\MiniAgent\"\n  $u = \"$env:LOCALAPPDATA\\Programs\\MiniAgent\\uninstall.exe\"; if (Test-Path $u) {{ & $u }}\n}}",
            fix = shell::PATH_FIX,
        )
    } else {
        let restore = if omarchy::replaced() { format!("  {} || exit\n", omarchy::script(false)?) } else { String::new() };
        let data = shell::sh_quote(&config::dir().to_string_lossy());
        let autostart = shell::sh_quote(&config::home().join(".config/autostart/miniagent.desktop").to_string_lossy());
        format!(
            "read -rp '{ASK}: ' a\n[ \"$a\" = YES ] && (\n{restore}  export PATH=\"$HOME/.local/bin:$PATH\"\n  pkill -x miniagent\n  if command -v hermes >/dev/null; then hermes uninstall --full --yes || echo 'Hermes was not fully removed.'; fi\n  sudo rm -f /etc/hermes/config.yaml /etc/hermes/.env || exit\n  sudo rmdir /etc/hermes 2>/dev/null\n  if [ -f /etc/audit/rules.d/50-miniagent.rules ]; then sudo rm /etc/audit/rules.d/50-miniagent.rules && sudo augenrules --load; fi\n  rm -rf {data} {autostart}\n  if pacman -Qq miniagent >/dev/null 2>&1; then sudo pacman -R miniagent; fi\n  echo 'Removed.'\n)"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_credential() {
        assert!(has_credential("", "", true));
        assert!(has_credential("", "ANTHROPIC_API_KEY=k", false));
        assert!(has_credential(r#"{"credential_pool":{"anthropic":[{}]}}"#, "", false));
        assert!(!has_credential(r#"{"credential_pool":{"anthropic":[]}}"#, "ANTHROPIC_API_KEY=\n", false));
    }

    #[cfg(unix)]
    #[test]
    fn scripts_are_valid_shell() {
        for s in [script().unwrap(), uninstall_script().unwrap()] {
            let ok = std::process::Command::new("bash").args(["-n", "-c", &s]).status().unwrap();
            assert!(ok.success(), "{s}");
        }
    }
}
