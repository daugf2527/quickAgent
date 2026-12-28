//! Keep the evidence gate and the reference lookup on the same edition syntax.
use regex::Regex;
use std::sync::LazyLock;

pub static EDITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(T[/／][A-Z][A-Z0-9]{0,19}|Q[/／][A-Z]{2,12}[0-9]{0,6}|DB[0-9]{2,4}(?:[/／]T)?|[A-Z]{2,8}(?:[/／][A-Z]{1,3})?)[ \t　]*([A-Z]{0,4}[0-9]{1,12}(?:[./][0-9]+)*)[ \t　]*[-—－–‑][ \t　]*((?:19|20)[0-9]{2})(?-u:\b)").unwrap()
});

pub fn key(s: &str) -> String {
    s.replace(['—', '－', '–', '‑'], "-")
        .replace('／', "/")
        .replace([' ', '\t', '　'], "")
        .to_ascii_uppercase()
}

pub fn first(s: &str) -> Option<String> {
    let c = EDITION.captures(s)?;
    let prefix = key(&c[1]);
    let space = if prefix.starts_with("Q/") { "" } else { " " };
    Some(format!("{prefix}{space}{}-{}", &c[2], &c[3]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn issued_editions() {
        for (raw, code) in [
            ("按Q／ZSD14 1010701—2024，查", "Q/ZSD141010701-2024"),
            ("Q/ZSD1421802.1-2018", "Q/ZSD1421802.1-2018"),
            ("DB15/T856-2015中", "DB15/T 856-2015"),
            ("按T／CWEC 66—2026查", "T/CWEC 66-2026"),
            ("JTG F80/1-2017", "JTG F80/1-2017"),
            ("按GB/T 51028-2015查", "GB/T 51028-2015"),
        ] {
            assert_eq!(first(raw).as_deref(), Some(code));
        }
        assert_eq!(first("GB 50194-20145"), None);
    }
}
