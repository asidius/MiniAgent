//! Quoting and terminal scripts.
use base64::{engine::general_purpose::STANDARD, Engine};

#[allow(dead_code)]
pub fn ps_quote(s: &str) -> String {
    // PowerShell treats curly quotes as quotes too.
    let mut out = String::from("'");
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            out.push(c);
        }
        out.push(c);
    }
    out + "'"
}

pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn quote(s: &str) -> String {
    if cfg!(windows) { ps_quote(s) } else { sh_quote(s) }
}

/// Re-read PATH, so a program installed a moment ago is found.
pub const PATH_FIX: &str = "$env:Path = [Environment]::GetEnvironmentVariable('Path','Machine') + ';' + [Environment]::GetEnvironmentVariable('Path','User')";
pub const SH_PATH: &str = "export PATH=\"$HOME/.local/bin:$PATH\"; hash -r";

/// PowerShell's -EncodedCommand form.
pub fn encode(script: &str) -> String {
    STANDARD.encode(script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_cannot_be_broken_out_of() {
        assert_eq!(ps_quote("a'b\u{2019}c"), "'a''b\u{2019}\u{2019}c'");
        assert_eq!(sh_quote("a'; rm -rf ~"), "'a'\\''; rm -rf ~'");
    }
}
