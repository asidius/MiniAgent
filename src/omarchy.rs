//! Omarchy only: MiniAgent in place of Omarchy's agent. It changes how the
//! desktop launches things; it is not a security boundary.
use crate::{config, shell};
use std::path::{Path, PathBuf};

const FILES: [(&str, &str); 3] = [
    ("replace.sh", include_str!("../assets/omarchy/replace.sh")),
    ("manifest.json", include_str!("../assets/omarchy/manifest.json")),
    ("BarWidget.qml", include_str!("../assets/omarchy/BarWidget.qml")),
];

pub fn present() -> bool {
    let root = std::env::var_os("OMARCHY_PATH").map(PathBuf::from).unwrap_or_else(|| "/usr/share/omarchy".into());
    !cfg!(windows) && (root.join("bin/omarchy-agent").exists() || Path::new("/usr/bin/omarchy-agent").exists())
}

pub fn replaced() -> bool {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| config::home().join(".local/state"));
    state.join("miniagent/block/omarchy-agent").exists()
}

fn write(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    FILES.iter().try_for_each(|(name, text)| std::fs::write(dir.join(name), text))
}

/// The terminal line that switches it on or off.
pub fn script(on: bool) -> Result<String, String> {
    let dir = config::dir().join("omarchy");
    write(&dir).map_err(|e| e.to_string())?;
    Ok(format!("bash {} {}", shell::sh_quote(&dir.join("replace.sh").to_string_lossy()), if on { "on" } else { "off" }))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, process::Command};

    #[test]
    fn switches_on_and_back_off() {
        let home = std::env::temp_dir().join(format!("mini-oma-{}", std::process::id()));
        let (bin, src) = (home.join("bin"), home.join("src"));
        write(&src).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(home.join(".config/hypr")).unwrap();
        std::fs::write(home.join(".config/hypr/bindings.lua"), "-- mine\n").unwrap();
        for name in ["omarchy-plugin-enable", "omarchy-plugin-disable", "omarchy-shell", "hyprctl", "pkill", "miniagent"] {
            std::fs::write(bin.join(name), "#!/bin/sh\necho \"$(basename $0) $*\" >> \"$HOME/calls\"\n").unwrap();
            std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let run = |program: &Path, args: &[&str]| {
            Command::new("sh").arg("-c").arg("\"$0\" \"$@\"").arg(program).args(args)
                .env_clear().env("HOME", &home).env("PATH", &path).status().unwrap().code()
        };
        let sh = Path::new("/bin/bash");
        let script = src.join("replace.sh");
        let script = script.to_str().unwrap();
        assert_eq!(run(sh, &[script, "on"]), Some(0));
        let stub = home.join(".local/state/miniagent/block/omarchy-agent");
        assert_eq!(run(&stub, &["--pick"]), Some(0));
        assert_eq!(run(&stub, &["--check"]), Some(1));
        assert!(std::fs::read_to_string(home.join("calls")).unwrap().contains("miniagent --launch"));
        assert_eq!(run(sh, &[script, "off"]), Some(0));
        assert!(!stub.exists());
        assert_eq!(std::fs::read_to_string(home.join(".config/hypr/bindings.lua")).unwrap(), "-- mine\n");
        let _ = std::fs::remove_dir_all(home);
    }
}
