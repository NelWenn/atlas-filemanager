//! Fills in a problem report for the tracker of this version, only when the user asks for it.
//!
//! What the address holds: the panic text (message, location, thread, version) and the start
//! of the symbolized stack. Minidumps stay local: they hold process memory. The user's home
//! path and account name are redacted first, and the page is public only once it is submitted.

use crate::update::ISSUES_URL;
use std::path::Path;
use url::form_urlencoded::byte_serialize;

/// GitHub escapes the address once more to ask for a sign-in, which up to doubles it, and
/// loses the report when that is over about 6.6 KB (measured on 2026-12-25).
const URL_LIMIT: usize = 3000;

/// The page of a new problem with the `.panic.txt` / `.stack.txt` among `reports` in it.
/// The names are those of the fields in `.github/ISSUE_TEMPLATE/bug_report.yml`.
pub fn issue_url(reports: &[impl AsRef<Path>], version: &str, summary: Option<&str>) -> String {
    let read = |suffix: &str| {
        reports
            .iter()
            .map(AsRef::as_ref)
            .find(|p| p.to_string_lossy().ends_with(suffix))
            .and_then(|p| std::fs::read(p).ok())
            .map(|bytes| redact(&String::from_utf8_lossy(&bytes)))
            .unwrap_or_default()
    };
    let log = format!("{}\n\n{}", read(".panic.txt"), read(".stack.txt"));
    compose(version, &redact(summary.unwrap_or_default()), log.trim())
}

fn compose(version: &str, summary: &str, log: &str) -> String {
    let mut url = format!("{ISSUES_URL}/new?template=bug_report.yml");
    let summary: String = summary.chars().take(100).collect();
    let system = format!(
        "{} {}",
        sysinfo::System::long_os_version().unwrap_or_default(),
        std::env::consts::ARCH
    );
    for (field, text) in [
        ("title", format!("Crash: {summary}").as_str()),
        ("version", version),
        ("os", &system),
        ("log", log),
    ] {
        url.extend(["&", field, "="]);
        for letter in text.chars() {
            let end = url.len();
            url.extend(byte_serialize(letter.encode_utf8(&mut [0; 4]).as_bytes()));
            if url.len() > URL_LIMIT {
                url.truncate(end);
                break;
            }
        }
    }
    url
}

/// Replaces the home directory and account name with placeholders.
fn redact(text: &str) -> String {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    redact_with(text, &home, &user)
}

fn redact_with(text: &str, home: &str, user: &str) -> String {
    let mut out = text.to_owned();
    if home.len() > 3 {
        out = replace_ignore_case(&out, home, "%USERPROFILE%");
        out = replace_ignore_case(&out, &home.replace('\\', "/"), "%USERPROFILE%");
        out = replace_ignore_case(&out, &home.replace('\\', r"\\"), "%USERPROFILE%");
    }
    // Short names would mangle unrelated words.
    if user.chars().count() >= 3 {
        out = replace_ignore_case(&out, user, "<user>");
    }
    out
}

fn replace_ignore_case(text: &str, needle: &str, with: &str) -> String {
    let lower_text = text.to_lowercase();
    let lower_needle = needle.to_lowercase();
    // Lowercasing can change byte lengths outside ASCII; fall back to exact.
    if lower_text.len() != text.len() || lower_needle.len() != needle.len() {
        return text.replace(needle, with);
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (start, _) in lower_text.match_indices(&lower_needle) {
        out.push_str(&text[last..start]);
        out.push_str(with);
        last = start + needle.len();
    }
    out.push_str(&text[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_and_account_are_redacted_case_insensitively() {
        let text = r"panicked at c:\users\Ana.Lopez\Documents\a.txt; thread of ana.lopez; C:/Users/Ana.Lopez/x";
        let out = redact_with(text, r"C:\Users\Ana.Lopez", "Ana.Lopez");
        assert!(!out.to_lowercase().contains("ana.lopez"), "{out}");
        assert!(out.contains(r"%USERPROFILE%\Documents\a.txt"), "{out}");
    }

    #[test]
    fn a_folder_named_unlike_the_account_is_redacted_in_every_spelling() {
        let text = r#"C:\Users\old.name\a "C:\\Users\\old.name\\b" C:/Users/old.name/c"#;
        let out = redact_with(text, r"C:\Users\old.name", "Ana");
        assert!(!out.contains("old.name"), "{out}");
    }

    #[test]
    fn short_account_names_are_left_alone() {
        assert_eq!(redact_with("main thread", "", "ma"), "main thread");
    }

    #[test]
    fn a_report_fills_in_the_form_and_a_long_one_is_cut_between_two_letters() {
        let fields = |url: &str| -> std::collections::HashMap<String, String> {
            let url = url::Url::parse(url).unwrap();
            url.query_pairs().into_owned().collect()
        };
        let log = "message: \"é\" & 100%\r\nlocation: C:\\a+b.rs:1";
        let form = fields(&compose("0.4.2", "é (a.rs:1)", log));
        assert_eq!(form["title"], "Crash: é (a.rs:1)");
        assert_eq!(
            (form["version"].as_str(), form["log"].as_str()),
            ("0.4.2", log)
        );

        let url = compose("0.4.2", "", &"é".repeat(URL_LIMIT));
        assert!(url.len() <= URL_LIMIT, "{}", url.len());
        assert!(fields(&url)["log"].chars().all(|letter| letter == 'é'));
    }

    #[test]
    fn the_form_has_the_fields_that_a_report_fills_in() {
        let form = include_str!("../../../.github/ISSUE_TEMPLATE/bug_report.yml");
        for field in ["version", "os", "log"] {
            assert!(form.contains(&format!("id: {field}\n")), "{field}");
        }
    }
}
