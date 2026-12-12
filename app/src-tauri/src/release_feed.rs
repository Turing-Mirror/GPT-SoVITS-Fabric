//! The changelog feed on the website.

use serde::Serialize;
use serde_json::Value;

use crate::update::compare_versions;

const RELEASE_SITE: &str = "https://www.turingmirror.com/releases/gpt-sovits-fabric";

fn s(v: Option<&Value>) -> String {
    v.and_then(|x| x.as_str()).unwrap_or("").trim().to_string()
}

fn first(d: &Value, keys: &[&str]) -> String {
    for k in keys {
        let got = s(d.get(*k));
        if !got.is_empty() {
            return got;
        }
    }
    String::new()
}

/// `YYMMDD`, tolerant of `YYYY-MM-DD` / `YYYYMMDD` / `YY-MM-DD`.
pub fn normalize_yymmdd(raw: &str) -> String {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    match digits.len() {
        6 => digits,
        8 => digits[2..].to_string(),
        _ => String::new(),
    }
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ChangelogEntry {
    pub version: String,
    pub date: String,
    pub title: String,
    pub notes: Vec<String>,
}

/// Parse `changelog.json`; newest first, unusable rows dropped.
pub fn parse_changelog(data: &Value) -> Vec<ChangelogEntry> {
    let rows = data
        .get("entries")
        .or_else(|| data.get("items"))
        .cloned()
        .unwrap_or(Value::Array(vec![]));
    let mut out: Vec<ChangelogEntry> = rows
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|d| {
                    let version = s(d.get("version"));
                    if version.is_empty() {
                        return None;
                    }
                    // Prefer localized highlights/notes, then Chinese primary.
                    // `highlights` is what build_catalog writes; older feeds used notes/items.
                    let mut notes = crate::i18n::pick_str_list(d, "highlights");
                    if notes.is_empty() {
                        notes = crate::i18n::pick_str_list(d, "notes");
                    }
                    if notes.is_empty() {
                        notes = crate::i18n::pick_str_list(d, "items");
                    }
                    // 一条要点都没有就退回整段 body，总比一片空白强。
                    if notes.is_empty() {
                        let body = crate::i18n::pick_str(d, "body");
                        if !body.is_empty() {
                            notes.push(body);
                        }
                    }
                    let title = {
                        let t = crate::i18n::pick_str(d, "title");
                        if t.is_empty() {
                            s(d.get("title"))
                        } else {
                            t
                        }
                    };
                    Some(ChangelogEntry {
                        version,
                        date: normalize_yymmdd(&first(d, &["date", "released"])),
                        title,
                        notes,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| compare_versions(&b.version, &a.version).cmp(&0));
    out
}

fn fetch_release_feed(file: &str, timeout_secs: u64) -> Result<Value, String> {
    crate::catalog::http_get_json(&format!("{RELEASE_SITE}/{file}"), timeout_secs)
}

pub fn fetch_changelog(timeout_secs: u64) -> Result<Vec<ChangelogEntry>, String> {
    fetch_release_feed("changelog.json", timeout_secs)
        .map(|v| parse_changelog(&v))
        .map_err(|e| crate::i18n::te("s.d2620f4b90", &e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn changelog_is_newest_first() {
        let data = json!({"entries": [
            {"version": "1.2.4", "notes": ["x"]},
            {"version": "1.3.0", "notes": ["y"]},
            {"version": "", "notes": ["dropped"]},
        ]});
        let rows = parse_changelog(&data);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].version, "1.3.0");
    }

    #[test]
    fn highlights_is_the_field_the_generator_actually_writes() {
        // 语言是进程级全局状态，别的测试改了会让这里的 t() 前后取到两种语言。
        let _g = crate::i18n::testing::pin("zh-CN");
        // 线上 changelog.json 写的是 highlights，解析器以前只认 notes/items，
        // 于是每条都解析成空列表：版本号和日期照常显示，正文一个字没有。
        let data = json!({"entries": [
            {"version": "1.2.4", "date": "260730",
             "highlights": [&crate::i18n::t("s.1937f75369"), &crate::i18n::t("s.754db380c0")],
             "body": "full body"},
        ]});
        let rows = parse_changelog(&data);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].notes.len(), 2);
        assert_eq!(rows[0].notes[0], crate::i18n::t("s.1937f75369"));
    }

    #[test]
    fn body_is_the_last_resort_so_the_entry_is_never_blank() {
        // 语言是进程级全局状态，别的测试改了会让这里的 t() 前后取到两种语言。
        let _g = crate::i18n::testing::pin("zh-CN");
        let data = json!({"entries": [{"version": "1.2.3", "body": "single body"}]});
        let rows = parse_changelog(&data);
        assert_eq!(rows[0].notes, vec!["single body"]);
    }

    #[test]
    fn yymmdd_normalisation() {
        assert_eq!(normalize_yymmdd("2026-07-30"), "260730");
        assert_eq!(normalize_yymmdd("260730"), "260730");
        assert_eq!(normalize_yymmdd("nope"), "");
    }
}
