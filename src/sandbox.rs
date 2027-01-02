//! How Hermes is kept in bounds.
//!
//! Linux: everything Hermes runs is inside bubblewrap and sees only its own folder
//! and the work folder. Both systems: an approval policy that only an administrator
//! can change. Hermes's own checks are not a boundary; these are.
use crate::{config, net, shell};
use std::{path::{Path, PathBuf}, process::Command};

pub const POLICY: &str = include_str!("../assets/policy.yaml");
const PINNED: &str = "HERMES_CONFIG_BACKEND=file\n";

pub fn managed_dir() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| "C:\\ProgramData".into()).join("hermes")
    } else {
        "/etc/hermes".into()
    }
}

fn same(file: &Path, want: &str) -> bool {
    std::fs::read_to_string(file).is_ok_and(|t| t.replace("\r\n", "\n") == want.replace("\r\n", "\n"))
}

/// Is the administrator's policy in place, unchanged?
pub fn locked() -> bool {
    let d = managed_dir();
    same(&d.join("config.yaml"), POLICY) && same(&d.join(".env"), PINNED)
}

pub fn hermes_home() -> PathBuf {
    if let Some(home) = std::env::var_os("HERMES_HOME") {
        return home.into();
    }
    // Where Hermes keeps it on Windows.
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(local).join("hermes");
        }
    }
    config::home().join(".hermes")
}

/// The work folder must not hand over the home folder or anything hidden in it.
pub fn check_work(work: &Path, home: &Path) -> Result<PathBuf, String> {
    let w = work.canonicalize().map_err(|_| "The work folder does not exist.".to_string())?;
    let home = home.canonicalize().unwrap_or_else(|_| home.into());
    let hidden = w.strip_prefix(&home).is_ok_and(|rest| rest.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.')));
    let system = ["/etc", "/usr", "/var", "/root", "/boot", "/proc", "/sys", "/dev", "/run"].iter().any(|d| w.starts_with(d));
    if home.starts_with(&w) || hidden || system {
        return Err("Pick a project folder, not your home, a hidden folder or a system folder.".into());
    }
    Ok(w)
}

/// Nor may it contain, or sit inside, Hermes's own folder.
fn apart(work: &Path, hermes: &Path) -> Result<(), String> {
    let hermes = hermes.canonicalize().unwrap_or_else(|_| hermes.into());
    if work.starts_with(&hermes) || hermes.starts_with(work) {
        return Err("The work folder and Hermes's own folder must be separate.".into());
    }
    Ok(())
}

/// bwrap's arguments, up to the program. `tty` is for a terminal the user types in.
pub fn bwrap_args(home: &Path, hermes: &Path, work: &Path, extra: Option<&Path>, tty: bool, env: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let mut a: Vec<String> = ["--unshare-user", "--unshare-pid", "--unshare-ipc", "--unshare-uts", "--unshare-cgroup-try", "--die-with-parent", "--cap-drop", "ALL", "--clearenv"]
        .map(String::from).to_vec();
    // Without a new session a program could type into the terminal it came from.
    if !tty {
        a.push("--new-session".into());
    }
    let mut add = |parts: &[&str]| a.extend(parts.iter().map(|p| p.to_string()));
    add(&["--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin", "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64", "--symlink", "usr/bin", "/sbin"]);
    add(&["--ro-bind", "/etc", "/etc", "--ro-bind-try", "/opt", "/opt", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--tmpfs", "/run"]);
    // Where /etc/resolv.conf points on many systems.
    add(&["--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve", "--ro-bind-try", "/run/NetworkManager", "/run/NetworkManager"]);
    add(&["--tmpfs", &s(home), "--bind", &s(hermes), &s(hermes)]);
    // Hermes's own program, and what it runs on, cannot be rewritten from inside.
    for p in [hermes.join("hermes-agent"), home.join(".local/bin"), home.join(".local/lib"), home.join(".local/share/uv")] {
        add(&["--ro-bind-try", &s(&p), &s(&p)]);
    }
    // Keys in .env are read, not rewritten.
    let keys = hermes.join(".env");
    add(&["--ro-bind-try", &s(&keys), &s(&keys)]);
    add(&["--bind", &s(work), &s(work)]);
    if let Some(e) = extra {
        add(&["--bind", &s(e), &s(e)]);
    }
    // Only these variables get in: no tokens or sockets from your session.
    let path = format!("{}:/usr/local/bin:/usr/bin", s(&home.join(".local/bin")));
    add(&["--setenv", "HOME", &s(home), "--setenv", "PATH", &path, "--setenv", "HERMES_HOME", &s(hermes), "--setenv", "HERMES_CONFIG_BACKEND", "file"]);
    for name in ["LANG", "LC_ALL", "TERM", "COLORTERM", "USER"] {
        if let Some(v) = env(name) {
            add(&["--setenv", name, &v]);
        }
    }
    add(&["--chdir", &s(work)]);
    a
}

/// The whole command line, up to where `hermes` goes.
fn wrapped(work: &Path, extra: Option<&Path>, tty: bool) -> Result<Vec<String>, String> {
    let home = config::home();
    let work = check_work(work, &home)?;
    let hermes = hermes_home();
    std::fs::create_dir_all(&hermes).map_err(|e| e.to_string())?;
    apart(&work, &hermes)?;
    let args = bwrap_args(&home, &hermes, &work, extra, tty, |n| std::env::var(n).ok());
    #[cfg(unix)]
    if net::limited() {
        let (mut line, proxy) = net::enter()?;
        line.push("bwrap".into());
        line.extend(args);
        for name in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
            line.extend(["--setenv", name, &proxy].map(String::from));
        }
        for name in ["NO_PROXY", "no_proxy"] {
            line.extend(["--setenv", name, "127.0.0.1,localhost,::1"].map(String::from));
        }
        return Ok(line);
    }
    Ok(std::iter::once("bwrap".to_string()).chain(args).collect())
}

/// A hidden Hermes command, held in bounds. It refuses to run without the lock.
pub fn hermes(args: &[&str], work: &Path, extra: Option<&Path>) -> Result<Command, String> {
    if !locked() {
        return Err("Lock Hermes down first: Settings, Hermes.".into());
    }
    let mut c = if cfg!(windows) {
        let mut c = Command::new(crate::hermes::program());
        c.env("HERMES_MANAGED_DIR", managed_dir()).env("HERMES_CONFIG_BACKEND", "file").current_dir(work);
        c
    } else {
        if outside_gateway() {
            return Err("A Hermes gateway is running outside the sandbox. Stop it under Settings, Phone.".into());
        }
        let line = wrapped(work, extra, false)?;
        let mut c = Command::new(&line[0]);
        c.args(&line[1..]).arg("hermes");
        c
    };
    c.args(args).env("PYTHONIOENCODING", "utf-8").env("NO_COLOR", "1");
    crate::chat::hide(&mut c);
    Ok(c)
}

/// The same, as a line for a terminal.
pub fn terminal_script(args: &[String], work: &Path) -> Result<String, String> {
    if !locked() {
        return Err("Lock Hermes down first: Settings, Hermes.".into());
    }
    let mut words: Vec<String> = if cfg!(windows) {
        vec!["&".into(), shell::quote("hermes")]
    } else {
        wrapped(work, None, true)?.iter().map(|a| shell::quote(a)).chain(["hermes".into()]).collect()
    };
    words.extend(args.iter().map(|a| shell::quote(a)));
    let line = words.join(" ");
    Ok(if cfg!(windows) {
        format!("{}\n$env:HERMES_MANAGED_DIR = {}; $env:HERMES_CONFIG_BACKEND = 'file'\n{line}", shell::PATH_FIX, shell::quote(&managed_dir().to_string_lossy()))
    } else {
        line
    })
}

/// A gateway started by a terminal or as a service would run tools with no sandbox.
pub fn outside_gateway() -> bool {
    if cfg!(windows) {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(hermes_home().join("gateway.pid")) else { return false };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return false };
    let mine = std::fs::read_link("/proc/self/ns/pid").map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    // A record from inside a sandbox names another process namespace.
    if v["pidns"].as_str().is_some_and(|ns| !mine.ends_with(&format!("[{ns}]"))) {
        return false;
    }
    let Some(pid) = v["pid"].as_u64() else { return false };
    std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| String::from_utf8_lossy(&c).contains("gateway"))
}

/// Write the policy where only an administrator can change it.
pub fn lock_script() -> Result<String, String> {
    let src = config::dir().join("lock");
    std::fs::create_dir_all(&src).map_err(|e| e.to_string())?;
    std::fs::write(src.join("config.yaml"), POLICY).map_err(|e| e.to_string())?;
    std::fs::write(src.join("env"), PINNED).map_err(|e| e.to_string())?;
    let (from, to) = (src.to_string_lossy().into_owned(), managed_dir().to_string_lossy().into_owned());
    Ok(if cfg!(windows) {
        let inner = format!(
            "New-Item -ItemType Directory -Force {to} | Out-Null\nCopy-Item -Force {a} {ca}\nCopy-Item -Force {b} {cb}\nicacls {to} /inheritance:r /grant:r '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-545:(OI)(CI)RX' | Out-Null\n[Environment]::SetEnvironmentVariable('HERMES_MANAGED_DIR', {to}, 'Machine')",
            to = shell::ps_quote(&to),
            a = shell::ps_quote(&format!("{from}\\config.yaml")), ca = shell::ps_quote(&format!("{to}\\config.yaml")),
            b = shell::ps_quote(&format!("{from}\\env")), cb = shell::ps_quote(&format!("{to}\\.env")),
        );
        format!("Start-Process powershell -Verb RunAs -Wait -ArgumentList '-NoProfile','-EncodedCommand','{}'\nif ($?) {{ 'Locked.' }}", shell::encode(&inner))
    } else {
        format!(
            "command -v bwrap >/dev/null || sudo pacman -S --needed bubblewrap\nsudo install -Dm644 {} {to}/config.yaml && sudo install -Dm644 {} {to}/.env && echo 'Locked.'",
            shell::sh_quote(&format!("{from}/config.yaml")), shell::sh_quote(&format!("{from}/env")),
        )
    })
}

/// Ask for the API key in a terminal, so MiniAgent never holds it.
pub fn key_script() -> &'static str {
    if cfg!(windows) {
        r#"$s = Read-Host 'Anthropic API key (console.anthropic.com), hidden' -AsSecureString
$k = [Runtime.InteropServices.Marshal]::PtrToStringAuto([Runtime.InteropServices.Marshal]::SecureStringToBSTR($s))
if ($k) {
  $d = if ($env:HERMES_HOME) { $env:HERMES_HOME } else { "$env:LOCALAPPDATA\hermes" }
  New-Item -ItemType Directory -Force $d | Out-Null
  $old = @(Get-Content "$d\.env" -ErrorAction SilentlyContinue | Where-Object { $_ -notmatch '^(ANTHROPIC_API_KEY|ANTHROPIC_TOKEN|CLAUDE_CODE_OAUTH_TOKEN)=' })
  [IO.File]::WriteAllLines("$d\.env", [string[]]($old + "ANTHROPIC_API_KEY=$k"))
  if (-not (Select-String -Quiet -Path "$d\config.yaml" -Pattern '^\s+default:' -ErrorAction SilentlyContinue)) {
    $m = if ($env:MINIAGENT_MODEL) { $env:MINIAGENT_MODEL } else { 'claude-sonnet-5-6' }
    hermes config set model.default $m
  }
}"#
    } else {
        r#"f="${HERMES_HOME:-$HOME/.hermes}/.env"; mkdir -p "$(dirname "$f")"; touch "$f"; chmod 600 "$f"
printf 'Anthropic API key (console.anthropic.com), hidden: '; read -rs k; echo
if [ -n "$k" ]; then
  sed -i '/^ANTHROPIC_API_KEY=/d; /^ANTHROPIC_TOKEN=/d; /^CLAUDE_CODE_OAUTH_TOKEN=/d' "$f"
  printf 'ANTHROPIC_API_KEY=%s\n' "$k" >> "$f"; unset k
  export PATH="$HOME/.local/bin:$PATH"
  grep -qs '^ *default:' "${f%.env}config.yaml" || hermes config set model.default "${MINIAGENT_MODEL:-claude-sonnet-5-6}"
fi"#
    }
}

/// Hermes's own installer, as its README gives it.
pub fn install_script() -> String {
    if cfg!(windows) {
        // No wizard: it could add a gateway service that runs outside the sandbox.
        format!("& ([scriptblock]::Create((irm https://hermesagent.com/install.ps1))) -NonInteractive\n{}", shell::PATH_FIX)
    } else {
        format!("command -v bwrap >/dev/null || sudo pacman -S --needed bubblewrap\ncurl -fsSL https://hermesagent.com/install.sh | bash -s -- --non-interactive && {}", shell::SH_PATH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_folder_cannot_expose_home() {
        let home = std::env::temp_dir().join(format!("mini-sb-{}", std::process::id()));
        for d in ["Work/a", ".ssh"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        assert!(check_work(&home.join("Work/a"), &home).is_ok());
        for bad in [home.clone(), home.join(".ssh"), home.parent().unwrap().into(), "/etc".into()] {
            assert!(check_work(&bad, &home).is_err(), "{bad:?}");
        }
        assert!(apart(&home.join("Work"), &home.join("Work/a")).is_err());
        assert!(apart(&home.join("Work/a"), &home.join("Work")).is_err());
        assert!(apart(&home.join("Work"), &home.join(".hermes")).is_ok());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn sandbox_lets_in_little() {
        let a = bwrap_args(Path::new("/home/a"), Path::new("/home/a/.hermes"), Path::new("/home/a/Work"), None, false, |_| None).join(" ");
        assert!(a.contains("--clearenv") && a.contains("--new-session") && a.contains("--tmpfs /home/a --bind /home/a/.hermes"));
        assert!(!a.contains("--bind /home/a /home/a"));
    }

    #[test]
    fn policy_keeps_asking() {
        for line in ["mode: manual", "terminal: ask", "write_file: ask", "adopt_external_logins: false", "provider: anthropic"] {
            assert!(POLICY.contains(line), "{line}");
        }
    }

    /// For trying the sandbox by hand: `cargo test print_sandbox -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_sandbox() {
        let home = config::home();
        let a = bwrap_args(&home, &hermes_home(), &home.join("Work"), None, false, |n| std::env::var(n).ok());
        println!("{}", a.join("\n"));
    }
}
