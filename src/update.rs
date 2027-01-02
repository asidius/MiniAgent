//! In-app updates from GitHub releases. Nothing installs without a click.
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{io::Read, sync::{Arc, LazyLock}, time::Duration};

const LATEST: &str = "https://api.github.com/repos/asidius/MiniAgent/releases/latest";
#[cfg(windows)]
const ASSET: &str = "MiniAgent-Setup.exe";
#[cfg(not(windows))]
const ASSET: &str = "miniagent-x86_64.pkg.tar.zst";
/// The release key, as 64 hex characters. While the file is empty, updates are only checksummed.
const KEY: &str = include_str!("../assets/update.pub");
const FROM: &str = "https://github.com/asidius/MiniAgent/releases/download/";

/// Set by the release build.
pub const VERSION: &str = match option_env!("MINIAGENT_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
}

fn number(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// The release, if it is newer than `current` and has an installer we can check.
fn newer(json: &Value, current: &str) -> Option<Release> {
    let version = json["tag_name"].as_str()?.trim_start_matches('v').to_string();
    if number(&version) <= number(current) {
        return None;
    }
    let asset = json["assets"].as_array()?.iter().find(|a| a["name"] == ASSET)?;
    let url = asset["browser_download_url"].as_str()?.to_string();
    let sha256 = asset["digest"].as_str()?.strip_prefix("sha256:")?.to_string();
    url.starts_with(FROM).then_some(Release { version, url, sha256 })
}

static AGENT: LazyLock<Result<ureq::Agent, String>> = LazyLock::new(|| {
    let tls = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    Ok(ureq::AgentBuilder::new().tls_connector(Arc::new(tls)).https_only(true).timeout(Duration::from_secs(120)).build())
});

fn get(url: &str) -> Result<ureq::Response, String> {
    AGENT.as_ref().map_err(Clone::clone)?.get(url).set("User-Agent", "MiniAgent").call().map_err(|e| e.to_string())
}

/// Ok(None) means up to date.
pub fn check() -> Result<Option<Release>, String> {
    let json: Value = get(LATEST)?.into_json().map_err(|e| e.to_string())?;
    Ok(newer(&json, VERSION))
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    (s.is_ascii() && s.len() % 2 == 0).then(|| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()).flatten()
}

/// Was `data` signed with the private half of `key`?
fn signed(key: &str, data: &[u8], signature: &str) -> bool {
    let Some(key) = unhex(key).and_then(|k| <[u8; 32]>::try_from(k).ok()).and_then(|k| VerifyingKey::from_bytes(&k).ok()) else { return false };
    let Some(signature) = unhex(signature).and_then(|s| Signature::from_slice(&s).ok()) else { return false };
    key.verify_strict(data, &signature).is_ok()
}

/// The release's file, checked against GitHub's checksum and, with a key set, its signature.
fn download(r: &Release) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    get(&r.url)?.into_reader().take(100 << 20).read_to_end(&mut data).map_err(|e| e.to_string())?;
    let sum: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if !sum.eq_ignore_ascii_case(&r.sha256) {
        return Err("The download did not match its checksum.".into());
    }
    if !KEY.trim().is_empty() {
        let signature = get(&format!("{}.sig", r.url))?.into_string().map_err(|e| e.to_string())?;
        if !signed(KEY, &data, &signature) {
            return Err("The download is not signed by MiniAgent's release key.".into());
        }
    }
    Ok(data)
}

/// Ask for the password and let a root copy do the update, then start the new one.
/// Nothing this user can write is ever handed to pacman.
#[cfg(not(windows))]
pub fn install(_: &Release) -> Result<(), String> {
    let status = std::process::Command::new("pkexec").args(["/usr/bin/miniagent", "--self-update"]).status().map_err(|e| format!("Can't run pkexec: {e}"))?;
    if !status.success() {
        return Err("The update wasn't installed.".into());
    }
    crate::linux::release();
    std::process::Command::new("/usr/bin/miniagent").spawn().map_err(|e| e.to_string())?;
    std::process::exit(0);
}

/// Runs as root: fetch the newest release, verify it and install it.
#[cfg(not(windows))]
pub fn self_update() -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        return Err("The update needs administrator rights.".into());
    }
    let data = download(&check()?.ok_or("Already up to date.")?)?;
    let dir = std::path::Path::new("/var/cache/miniagent");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| e.to_string())?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    let file = dir.join(ASSET);
    std::fs::write(&file, data).map_err(|e| e.to_string())?;
    let status = std::process::Command::new("/usr/bin/pacman").args(["-U", "--noconfirm"]).arg(&file).status();
    let _ = std::fs::remove_file(&file);
    match status {
        Ok(s) if s.success() => Ok(()),
        _ => Err("pacman didn't install the update.".into()),
    }
}

/// Download, verify and start the installer, which restarts the app.
#[cfg(windows)]
pub fn install(r: &Release) -> Result<(), String> {
    let data = download(r)?;
    let dir = crate::config::dir().join("update");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(ASSET);
    std::fs::write(&file, data).map_err(|e| e.to_string())?;
    std::process::Command::new(file).arg("/S").spawn().map(drop).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_signatures() {
        // RFC 8032, test 2: one byte, 0x72.
        let key = "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c";
        let sig = "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00";
        assert!(signed(key, &[0x72], sig));
        assert!(!signed(key, &[0x73], sig));
        assert!(!signed("", &[0x72], sig));
    }

    #[test]
    fn only_newer_checked_installers() {
        let j = serde_json::json!({"tag_name": "v1.0.10", "assets": [{"name": ASSET, "digest": "sha256:ab", "browser_download_url": format!("{FROM}v1.0.10/{ASSET}")}]});
        assert_eq!(newer(&j, "1.0.9").unwrap().version, "1.0.10");
        assert_eq!(newer(&j, "1.0.10"), None);
        let mut bad = j.clone();
        bad["assets"][0]["browser_download_url"] = "https://example.com/x.exe".into();
        assert_eq!(newer(&bad, "1.0.0"), None);
    }
}
