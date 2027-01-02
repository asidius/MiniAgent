//! New crashes in the Windows Application log.

pub struct Crash {
    pub record: u64,
    pub app: String,
    pub module: String,
    pub code: String,
}

fn between<'a>(s: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let s = &s[s.find(a)? + a.len()..];
    Some(&s[..s.find(b)?])
}

/// Parse `wevtutil ... /f:xml` output for event 1000 (Application Error).
pub fn parse(xml: &str) -> Vec<Crash> {
    xml.split("</Event>").filter_map(|e| {
        let record = between(e, "<EventRecordID>", "<")?.parse().ok()?;
        let data: Vec<&str> = e.split("<Data").skip(1).filter_map(|d| between(d, ">", "</Data>")).collect();
        // Names and codes go into a prompt, so keep them plain.
        let plain = |i: usize| data.get(i).map(|s| s.chars().filter(|c| c.is_alphanumeric() || " ._-".contains(*c)).take(80).collect::<String>()).unwrap_or_default();
        Some(Crash { record, app: plain(0), module: plain(3), code: plain(6) })
    }).filter(|c| !c.app.is_empty()).collect()
}

pub fn latest() -> Option<Crash> {
    if !cfg!(windows) {
        return None;
    }
    let out = crate::sys::quiet("wevtutil", &["qe", "Application", "/q:*[System[Provider[@Name='Application Error'] and (EventID=1000)]]", "/c:1", "/rd:true", "/f:xml"])?;
    parse(&out).into_iter().next()
}

pub fn prompt(c: &Crash) -> String {
    format!("{} crashed (faulting module {}, exception {}, event record {}). Find the likely cause from the Windows event log. Change nothing without asking.", c.app, c.module, c.code, c.record)
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_an_event() {
        let x = "<Event><System><EventRecordID>7</EventRecordID></System><EventData><Data Name='AppName'>a.exe</Data><Data>1</Data><Data>2</Data><Data>m.dll</Data><Data>3</Data><Data>4</Data><Data>c0000005</Data></EventData></Event>";
        let c = super::parse(x);
        assert_eq!((c[0].record, c[0].app.as_str(), c[0].module.as_str(), c[0].code.as_str()), (7, "a.exe", "m.dll", "c0000005"));
    }
}
