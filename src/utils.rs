use chrono::{Datelike, Local};
use regex::Regex;
use std::sync::LazyLock;

static URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https?://[^\s<>"'`，。、；：！？》）】\)]+"#).expect("valid url regex")
});

static SOURCES_HEADING_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?im)^(?:#{1,6}\s*)?(?:\*\*|__)?\s*(sources?|references?|citations?|信源|参考资料|参考|引用|来源列表|来源)\s*(?:\*\*|__)?(?:\s*[（(][^)\n]*[)）])?\s*[:：]?\s*$",
    )
    .expect("valid sources heading regex")
});

static SOURCES_FN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?im)(^|\n)\s*(sources|source|citations|citation|references|reference|citation_card|source_cards|source_card)\s*\(",
    )
    .expect("valid sources fn regex")
});

static MD_LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\[([^\]]+)\]\((https?://[^)]+)\)"#).expect("valid md link regex"));

pub fn needs_time_context(query: &str) -> bool {
    const CN: &[&str] = &[
        "当前", "现在", "今天", "明天", "昨天", "本周", "上周", "下周", "这周", "本月", "上月",
        "下月", "这个月", "今年", "去年", "明年", "最新", "最近", "近期", "刚刚", "刚才", "实时",
        "即时", "目前",
    ];
    const EN: &[&str] = &[
        "current",
        "now",
        "today",
        "tomorrow",
        "yesterday",
        "this week",
        "last week",
        "next week",
        "this month",
        "last month",
        "next month",
        "this year",
        "last year",
        "next year",
        "latest",
        "recent",
        "recently",
        "just now",
        "real-time",
        "realtime",
        "up-to-date",
    ];

    let lower = query.to_lowercase();
    CN.iter().any(|kw| query.contains(kw)) || EN.iter().any(|kw| lower.contains(kw))
}

pub fn local_time_context() -> String {
    let now = Local::now();
    let weekday = match now.weekday().num_days_from_monday() {
        0 => "星期一",
        1 => "星期二",
        2 => "星期三",
        3 => "星期四",
        4 => "星期五",
        5 => "星期六",
        _ => "星期日",
    };
    format!(
        "[Current Time Context]\n- Date: {} ({})\n- Time: {}\n- Timezone: {}\n",
        now.format("%Y-%m-%d"),
        weekday,
        now.format("%H:%M:%S"),
        now.format("%Z")
    )
}

pub fn extract_unique_urls(text: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut urls = Vec::new();
    for m in URL_RE.find_iter(text) {
        let url = m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?']).to_string();
        if seen.insert(url.clone()) {
            urls.push(url);
        }
    }
    urls
}

pub fn split_csv(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub fn split_answer_and_sources(text: &str) -> (String, Vec<serde_json::Value>) {
    let raw = text.trim();
    if raw.is_empty() {
        return (String::new(), Vec::new());
    }

    if let Some(found) = split_function_call_sources(raw) {
        return found;
    }
    if let Some(found) = split_heading_sources(raw) {
        return found;
    }
    if let Some(found) = split_tail_link_block(raw) {
        return found;
    }
    (raw.to_string(), Vec::new())
}

fn split_function_call_sources(text: &str) -> Option<(String, Vec<serde_json::Value>)> {
    let matches: Vec<_> = SOURCES_FN_RE.find_iter(text).collect();
    for m in matches.into_iter().rev() {
        let open_paren_idx = m.end().saturating_sub(1);
        let (close_idx, args_text) = extract_balanced_call_at_end(text, open_paren_idx)?;
        if !text[close_idx + 1..].trim().is_empty() {
            continue;
        }
        let sources = parse_sources_payload(&args_text);
        if !sources.is_empty() {
            return Some((text[..m.start()].trim_end().to_string(), sources));
        }
    }
    None
}

fn extract_balanced_call_at_end(text: &str, open_paren_idx: usize) -> Option<(usize, String)> {
    if text.as_bytes().get(open_paren_idx)? != &b'(' {
        return None;
    }
    let bytes = text.as_bytes();
    let mut depth = 1i32;
    let mut in_string: Option<u8> = None;
    let mut escape = false;
    for idx in open_paren_idx + 1..bytes.len() {
        let ch = bytes[idx];
        if let Some(current) = in_string {
            if escape {
                escape = false;
                continue;
            }
            if ch == b'\\' {
                escape = true;
                continue;
            }
            if ch == current {
                in_string = None;
            }
            continue;
        }
        if ch == b'\'' || ch == b'"' {
            in_string = Some(ch);
            continue;
        }
        if ch == b'(' {
            depth += 1;
        } else if ch == b')' {
            depth -= 1;
            if depth == 0 {
                return Some((idx, text[open_paren_idx + 1..idx].to_string()));
            }
        }
    }
    None
}

fn split_heading_sources(text: &str) -> Option<(String, Vec<serde_json::Value>)> {
    let matches: Vec<_> = SOURCES_HEADING_RE.find_iter(text).collect();
    for m in matches.into_iter().rev() {
        let sources = extract_sources_from_text(&text[m.start()..]);
        if !sources.is_empty() {
            return Some((text[..m.start()].trim_end().to_string(), sources));
        }
    }
    None
}

fn split_tail_link_block(text: &str) -> Option<(String, Vec<serde_json::Value>)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut idx = lines.len();
    while idx > 0 && lines[idx - 1].trim().is_empty() {
        idx -= 1;
    }
    if idx == 0 {
        return None;
    }
    let tail_end = idx - 1;
    let mut start = tail_end;
    let mut count = 0usize;
    loop {
        let line = lines[start].trim();
        if line.is_empty() || is_link_only_line(line) {
            if !line.is_empty() {
                count += 1;
            }
            if start == 0 {
                break;
            }
            start -= 1;
            continue;
        }
        start += 1;
        break;
    }
    if count < 2 {
        return None;
    }
    let block = lines[start..=tail_end].join("\n");
    let sources = extract_sources_from_text(&block);
    if sources.is_empty() {
        return None;
    }
    Some((lines[..start].join("\n").trim_end().to_string(), sources))
}

fn is_link_only_line(line: &str) -> bool {
    let stripped = Regex::new(r#"^\s*(?:[-*]|\d+\.)\s*"#)
        .expect("valid leading list regex")
        .replace(line, "")
        .trim()
        .to_string();
    stripped.starts_with("http://")
        || stripped.starts_with("https://")
        || MD_LINK_RE.is_match(&stripped)
}

fn parse_sources_payload(payload: &str) -> Vec<serde_json::Value> {
    let payload = payload.trim().trim_end_matches(';').trim();
    if payload.is_empty() {
        return Vec::new();
    }
    serde_json::from_str::<serde_json::Value>(payload)
        .ok()
        .map(normalize_sources)
        .unwrap_or_else(|| extract_sources_from_text(payload))
}

fn extract_sources_from_text(text: &str) -> Vec<serde_json::Value> {
    let mut sources = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for caps in MD_LINK_RE.captures_iter(text) {
        let title = caps.get(1).map(|m| m.as_str()).unwrap_or_default();
        let url = caps.get(2).map(|m| m.as_str()).unwrap_or_default();
        if seen.insert(url.to_string()) {
            sources.push(serde_json::json!({ "title": title, "url": url }));
        }
    }
    for url in extract_unique_urls(text) {
        if seen.insert(url.clone()) {
            sources.push(serde_json::json!({ "url": url }));
        }
    }
    sources
}

fn normalize_sources(value: serde_json::Value) -> Vec<serde_json::Value> {
    match value {
        serde_json::Value::Array(items) => items
            .into_iter()
            .filter_map(|item| match item {
                serde_json::Value::String(url) if !url.trim().is_empty() => {
                    Some(serde_json::json!({ "url": url }))
                }
                serde_json::Value::Object(map) if map.get("url").is_some() => {
                    Some(serde_json::Value::Object(map))
                }
                _ => None,
            })
            .collect(),
        serde_json::Value::Object(map) => {
            for key in ["sources", "citations", "references", "urls"] {
                if let Some(value) = map.get(key) {
                    return normalize_sources(value.clone());
                }
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

pub const SEARCH_PROMPT: &str = include_str!("prompts/search_prompt.txt");
pub const FETCH_PROMPT: &str = include_str!("prompts/fetch_prompt.txt");
pub const URL_DESCRIBE_PROMPT: &str = include_str!("prompts/url_describe_prompt.txt");
pub const RANK_SOURCES_PROMPT: &str = include_str!("prompts/rank_sources_prompt.txt");

#[cfg(test)]
mod tests {
    use super::{extract_unique_urls, needs_time_context, split_answer_and_sources};

    #[test]
    fn detects_time_context_keywords() {
        assert!(needs_time_context("最新的 Rust MCP SDK 版本"));
        assert!(needs_time_context("today weather in shanghai"));
        assert!(!needs_time_context("what is rust ownership"));
    }

    #[test]
    fn extracts_unique_urls_in_order() {
        let urls = extract_unique_urls("See https://a.com and https://b.com and https://a.com/test");
        assert_eq!(urls, vec!["https://a.com", "https://b.com", "https://a.com/test"]);
    }

    #[test]
    fn splits_tail_source_block() {
        let (answer, sources) = split_answer_and_sources(
            "Answer body\n\n- [One](https://one.example)\n- [Two](https://two.example)\n",
        );
        assert_eq!(answer, "Answer body");
        assert_eq!(sources.len(), 2);
    }
}
