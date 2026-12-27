//! Just enough Markdown for chat replies. The software renderer has no rich text, so
//! headings, bullets and code are blocks and inline markers are dropped.

pub const TEXT: i32 = 0;
pub const HEADING: i32 = 1;
pub const ITEM: i32 = 2;
pub const CODE: i32 = 3;

#[derive(Debug, PartialEq)]
pub struct Block {
    pub kind: i32,
    pub text: String,
    /// A list item's bullet or number, or a code block's language.
    pub mark: String,
}

/// Drop bold and code markers and keep a link's address beside its words.
fn plain(s: &str) -> String {
    s.replace("**", "").replace('`', "").replace("](", " (").replace('[', if s.contains("](") { "" } else { "[" })
}

fn item(line: &str) -> Option<(String, &str)> {
    let t = line.trim_start();
    if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
        return Some(("•".into(), rest));
    }
    let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let rest = t[digits..].strip_prefix(". ")?;
    (digits > 0 && digits < 4).then(|| (format!("{}.", &t[..digits]), rest))
}

pub fn blocks(src: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut code: Option<(String, Vec<&str>)> = None;
    let mut para: Vec<String> = Vec::new();
    let flush = |para: &mut Vec<String>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block { kind: TEXT, text: para.join("\n"), mark: String::new() });
            para.clear();
        }
    };
    for line in src.lines() {
        let fence = line.trim_start().strip_prefix("```");
        if let Some((lang, lines)) = &mut code {
            if fence.is_some() {
                out.push(Block { kind: CODE, text: lines.join("\n"), mark: lang.clone() });
                code = None;
            } else {
                lines.push(line);
            }
        } else if let Some(lang) = fence {
            flush(&mut para, &mut out);
            code = Some((lang.trim().to_string(), Vec::new()));
        } else if line.trim().is_empty() {
            flush(&mut para, &mut out);
        } else if line.starts_with('#') {
            flush(&mut para, &mut out);
            out.push(Block { kind: HEADING, text: plain(line.trim_start_matches('#').trim()), mark: String::new() });
        } else if let Some((mark, rest)) = item(line) {
            flush(&mut para, &mut out);
            out.push(Block { kind: ITEM, text: plain(rest), mark });
        } else {
            para.push(plain(line));
        }
    }
    flush(&mut para, &mut out);
    // A reply still streaming may not have closed its code block.
    if let Some((lang, lines)) = code {
        out.push(Block { kind: CODE, text: lines.join("\n"), mark: lang });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_blocks() {
        let b = blocks("## Title\nSome **bold** `x`.\n\n- one\n2. two\n```sh\nls\n```\n```\nopen");
        let got: Vec<_> = b.iter().map(|b| (b.kind, b.text.as_str(), b.mark.as_str())).collect();
        assert_eq!(got, [(HEADING, "Title", ""), (TEXT, "Some bold x.", ""), (ITEM, "one", "•"), (ITEM, "two", "2."), (CODE, "ls", "sh"), (CODE, "open", "")]);
    }
}
