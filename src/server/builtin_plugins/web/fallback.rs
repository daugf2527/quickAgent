//! Keyless public web search fallback via Bing RSS XML endpoints.
//!
//! Used automatically by `web.search` when no DeepSeek search credential is
//! configured, so agents can research the live web out of the box on Windows,
//! macOS, and Linux without requiring any API key.
use anyhow::{Result, bail, ensure};
use futures::StreamExt;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::OnceLock, time::Duration};

use super::{MAX_RESPONSE_BYTES, SearchArgs, public_url, validate_search_args};

const GLOBAL_BING_RSS: &str = "https://www.bing.com/search";
const CN_BING_RSS: &str = "https://cn.bing.com/search";
const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FallbackItem {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub date: Option<String>,
    pub site_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedQuery {
    effective_query: String,
    include_sites: Vec<String>,
    exclude_sites: Vec<String>,
}

pub(super) async fn search(args: &SearchArgs) -> Result<Value> {
    let raw_query = validate_search_args(args)?;
    let parsed = rewrite_query_for_bing_rss(raw_query);
    let client = build_client()?;
    let prefer_cn = has_cjk(raw_query) && parsed.include_sites.is_empty();
    let endpoints = if prefer_cn {
        [CN_BING_RSS, GLOBAL_BING_RSS]
    } else {
        [GLOBAL_BING_RSS, CN_BING_RSS]
    };
    search_endpoints(&client, raw_query, &parsed, args.count, &endpoints).await
}

fn build_client() -> Result<reqwest::Client> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many redirects");
        }
        let url = attempt.url();
        let allowed_scheme = matches!(url.scheme(), "https" | "http");
        let allowed_host = url.host_str().is_some_and(|host| {
            let host = host.to_ascii_lowercase();
            host == "bing.com" || host.ends_with(".bing.com")
        });
        if allowed_scheme && allowed_host {
            attempt.follow()
        } else {
            attempt.stop()
        }
    });
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(policy)
        .user_agent(USER_AGENT)
        .build()
        .map_err(|_| anyhow::anyhow!("WEB_NETWORK_ERROR: failed to initialize search HTTP client"))
}

async fn search_endpoints(
    client: &reqwest::Client,
    raw_query: &str,
    parsed: &ParsedQuery,
    count: usize,
    endpoints: &[&str],
) -> Result<Value> {
    let mut last_error: Option<String> = None;
    let mut collected: Vec<FallbackItem> = Vec::new();
    let mut seen_urls: HashSet<String> = HashSet::new();

    for &endpoint in endpoints {
        match fetch_endpoint_pages(client, endpoint, raw_query, parsed, count).await {
            Ok(items) => {
                for item in items {
                    if is_excluded_site(&item.url, &parsed.exclude_sites) {
                        continue;
                    }
                    let key = normalize_url_key(&item.url);
                    if seen_urls.insert(key) {
                        collected.push(item);
                    }
                }
                if collected.len() >= count {
                    break;
                }
                if !collected.is_empty() {
                    // Primary endpoint already returned real hits; no need to mix locales unless empty.
                    break;
                }
            }
            Err(err) => {
                last_error = Some(err.to_string());
            }
        }
    }

    if collected.is_empty() {
        if let Some(err) = last_error {
            bail!(
                "{err}. Keyless fallback search failed; check network/proxy, configure a DeepSeek credential in 设置 → 专用模型 → 联网搜索 → 搜索凭据, or use browser.open."
            );
        }
    }

    // If caller specified site: filters, prioritize matching hosts first.
    if !parsed.include_sites.is_empty() {
        collected.sort_by_key(|item| {
            if matches_any_site(&item.url, &parsed.include_sites) {
                0u8
            } else {
                1u8
            }
        });
    }
    collected.truncate(count);

    let results: Vec<Value> = collected
        .into_iter()
        .map(|item| {
            json!({
                "title": item.title,
                "url": item.url,
                "snippet": item.snippet,
                "date": item.date,
                "site_name": item.site_name,
            })
        })
        .collect();

    Ok(json!({
        "query": raw_query,
        "results": results,
        "provider": "bing-rss",
        "retrieved_at": chrono::Utc::now().to_rfc3339(),
    }))
}

async fn fetch_endpoint_pages(
    client: &reqwest::Client,
    endpoint: &str,
    raw_query: &str,
    parsed: &ParsedQuery,
    count: usize,
) -> Result<Vec<FallbackItem>> {
    let mut all = fetch_rss_page(client, endpoint, &parsed.effective_query, raw_query, None).await?;
    if count > all.len() && all.len() >= 8 {
        let next_first = all.len() + 1;
        if let Ok(more) =
            fetch_rss_page(client, endpoint, &parsed.effective_query, raw_query, Some(next_first))
                .await
        {
            all.extend(more);
        }
    }
    Ok(all)
}

async fn fetch_rss_page(
    client: &reqwest::Client,
    endpoint: &str,
    query: &str,
    raw_query: &str,
    first: Option<usize>,
) -> Result<Vec<FallbackItem>> {
    let mut url = reqwest::Url::parse(endpoint)
        .map_err(|_| anyhow::anyhow!("WEB_NETWORK_ERROR: invalid search endpoint"))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("format", "rss");
        pairs.append_pair("q", query);
        if !has_cjk(raw_query) && endpoint.contains("www.bing.com") {
            pairs.append_pair("setlang", "en");
        }
        if let Some(offset) = first {
            pairs.append_pair("first", &offset.to_string());
        }
    }

    let accept_lang = if has_cjk(raw_query) {
        "zh-CN,zh;q=0.9,en;q=0.8"
    } else {
        "en-US,en;q=0.9,zh-CN;q=0.7"
    };

    let response = client
        .get(url)
        .header(ACCEPT, "application/rss+xml, application/xml, text/xml;q=0.9, */*;q=0.1")
        .header(ACCEPT_LANGUAGE, accept_lang)
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("WEB_NETWORK_ERROR: keyless search request failed or timed out"))?;

    let status = response.status();
    if !status.is_success() {
        let code = match status.as_u16() {
            408 | 429 | 500..=599 => "WEB_TEMPORARY_ERROR",
            _ => "WEB_UPSTREAM_ERROR",
        };
        bail!("{code}: keyless search returned HTTP {}", status.as_u16());
    }

    ensure!(
        response
            .content_length()
            .is_none_or(|n| n <= MAX_RESPONSE_BYTES as u64),
        "WEB_RESPONSE_TOO_LARGE: keyless search response exceeded size limit"
    );

    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk
            .map_err(|_| anyhow::anyhow!("WEB_NETWORK_ERROR: incomplete keyless search response"))?;
        ensure!(
            bytes.len().saturating_add(chunk.len()) <= MAX_RESPONSE_BYTES,
            "WEB_RESPONSE_TOO_LARGE: keyless search response exceeded size limit"
        );
        bytes.extend_from_slice(&chunk);
    }

    let body = String::from_utf8_lossy(&bytes);
    parse_bing_rss(&body)
}

/// Rewrite search operators that anonymous Bing RSS mishandles (notably `site:`)
/// while preserving user intent and recording host filters for post-ranking/filtering.
fn rewrite_query_for_bing_rss(raw: &str) -> ParsedQuery {
    let mut include_sites = Vec::new();
    let mut exclude_sites = Vec::new();
    let mut kept_tokens = Vec::new();
    let mut brand_hints = Vec::new();

    for token in split_query_tokens(raw) {
        let lower = token.to_ascii_lowercase();
        if let Some(site) = lower.strip_prefix("site:") {
            let host = clean_site_token(site);
            if !host.is_empty() {
                if let Some(hint) = brand_hint_from_host(&host) {
                    brand_hints.push(hint);
                }
                include_sites.push(host);
            }
            continue;
        }
        if let Some(site) = lower.strip_prefix("-site:") {
            let host = clean_site_token(site);
            if !host.is_empty() {
                exclude_sites.push(host);
            }
            continue;
        }
        if lower.starts_with("lang:") {
            continue;
        }
        if let Some(date_val) = lower.strip_prefix("after:").or_else(|| lower.strip_prefix("before:")) {
            if let Some(year) = date_val.get(..4).filter(|y| y.bytes().all(|b| b.is_ascii_digit())) {
                kept_tokens.push(year.to_owned());
            }
            continue;
        }
        kept_tokens.push(token);
    }

    let existing_lower = kept_tokens.join(" ").to_ascii_lowercase();
    for hint in brand_hints {
        if !existing_lower.contains(&hint) {
            kept_tokens.insert(0, hint);
        }
    }

    let effective_query = if kept_tokens.is_empty() {
        raw.trim().to_owned()
    } else {
        kept_tokens.join(" ")
    };

    ParsedQuery {
        effective_query,
        include_sites,
        exclude_sites,
    }
}

fn split_query_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in raw.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                current.push(ch);
            }
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn clean_site_token(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_matches('"')
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    trimmed
        .split('/')
        .next()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

fn brand_hint_from_host(host: &str) -> Option<String> {
    let parts: Vec<&str> = host.split('.').filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 {
        return None;
    }
    // Handle multi-label public suffixes like `.co.uk`, `.com.cn`, `.org.cn`
    let second_last = parts[parts.len() - 2];
    let candidate = if parts.len() >= 3
        && matches!(second_last, "com" | "co" | "org" | "net" | "gov" | "edu" | "ac")
    {
        parts[parts.len() - 3]
    } else {
        second_last
    };
    if candidate == "www" || candidate.len() < 2 {
        None
    } else {
        Some(candidate.to_owned())
    }
}

pub(super) fn parse_bing_rss(xml: &str) -> Result<Vec<FallbackItem>> {
    if !xml.contains("<rss") && !xml.contains("<item") {
        bail!("WEB_INVALID_RESPONSE: keyless search did not return an RSS feed");
    }
    static ITEM_RE: OnceLock<regex::Regex> = OnceLock::new();
    let item_re = ITEM_RE.get_or_init(|| regex::Regex::new(r"(?is)<item\b[^>]*>(.*?)</item>").unwrap());

    let mut items = Vec::new();
    for caps in item_re.captures_iter(xml) {
        let block = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let Some(raw_link) = extract_tag(block, "link") else {
            continue;
        };
        let cleaned_link = decode_xml_text(&raw_link);
        let Ok(url) = public_url(cleaned_link.trim()) else {
            continue;
        };
        if is_bing_wrapper_url(&url) {
            continue;
        }
        let title = extract_tag(block, "title")
            .map(|t| clean_plain_text(&t, 1000))
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let snippet = extract_tag(block, "description")
            .map(|d| clean_plain_text(&d, 4000))
            .unwrap_or_default();
        let date = extract_tag(block, "pubDate").and_then(|d| normalize_pub_date(&d));
        let site_name = reqwest::Url::parse(&url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.strip_prefix("www.").unwrap_or(h).to_owned()))
            .map(|h| h.chars().take(500).collect());

        items.push(FallbackItem {
            title,
            url,
            snippet,
            date,
            site_name,
        });
    }
    Ok(items)
}

fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let lower = xml.to_ascii_lowercase();
    let start_idx = lower.find(&open.to_ascii_lowercase())?;
    let after_open = &xml[start_idx + open.len()..];
    let gt_offset = after_open.find('>')?;
    let content_start = start_idx + open.len() + gt_offset + 1;
    let rest_lower = &lower[content_start..];
    let end_offset = rest_lower.find(&close.to_ascii_lowercase())?;
    Some(xml[content_start..content_start + end_offset].to_owned())
}

fn decode_xml_text(raw: &str) -> String {
    let trimmed = raw.trim();
    let unwrapped = if let Some(inner) = trimmed
        .strip_prefix("<![CDATA[")
        .and_then(|s| s.strip_suffix("]]>"))
    {
        inner
    } else {
        trimmed
    };
    decode_entities(unwrapped)
}

fn clean_plain_text(raw: &str, max_chars: usize) -> String {
    static TAG_RE: OnceLock<regex::Regex> = OnceLock::new();
    let tag_re = TAG_RE.get_or_init(|| regex::Regex::new(r"(?is)<[^>]+>").unwrap());
    let decoded = decode_xml_text(raw);
    let stripped = tag_re.replace_all(&decoded, " ");
    stripped
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi_rel) = input[i + 1..].find(';') {
                if semi_rel <= 12 {
                    let entity = &input[i + 1..i + 1 + semi_rel];
                    if let Some(decoded) = decode_single_entity(entity) {
                        out.push_str(&decoded);
                        i += semi_rel + 2;
                        continue;
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn decode_single_entity(entity: &str) -> Option<String> {
    match entity {
        "amp" => Some("&".into()),
        "lt" => Some("<".into()),
        "gt" => Some(">".into()),
        "quot" => Some("\"".into()),
        "apos" => Some("'".into()),
        "nbsp" => Some(" ".into()),
        "mdash" => Some("—".into()),
        "ndash" => Some("–".into()),
        "middot" => Some("·".into()),
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            u32::from_str_radix(&entity[2..], 16)
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string())
        }
        _ if entity.starts_with('#') => entity[1..]
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string()),
        _ => None,
    }
}

fn normalize_pub_date(raw: &str) -> Option<String> {
    let cleaned = clean_plain_text(raw, 100);
    if cleaned.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(&cleaned) {
        return Some(dt.format("%Y-%m-%d").to_string());
    }
    // Localized Chinese Bing RSS format, e.g. "周一, 21 12月 2026 02:14:00 GMT"
    static ZH_DATE_RE: OnceLock<regex::Regex> = OnceLock::new();
    let zh_re =
        ZH_DATE_RE.get_or_init(|| regex::Regex::new(r"(\d{1,2})\s+(\d{1,2})月\s+(\d{4})").unwrap());
    if let Some(caps) = zh_re.captures(&cleaned) {
        let day: u32 = caps[1].parse().ok()?;
        let month: u32 = caps[2].parse().ok()?;
        let year: u32 = caps[3].parse().ok()?;
        if (1..=12).contains(&month) && (1..=31).contains(&day) {
            return Some(format!("{year:04}-{month:02}-{day:02}"));
        }
    }
    Some(cleaned)
}

fn is_bing_wrapper_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    (host == "bing.com" || host.ends_with(".bing.com"))
        && (parsed.path().starts_with("/search") || parsed.path().starts_with("/ck/"))
}

fn has_cjk(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}'))
}

fn normalize_url_key(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn host_matches_site(host: &str, site: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let site = site.to_ascii_lowercase();
    host == site || host.ends_with(&format!(".{site}"))
}

fn matches_any_site(url: &str, sites: &[String]) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    sites.iter().any(|s| host_matches_site(host, s))
}

fn is_excluded_site(url: &str, excludes: &[String]) -> bool {
    !excludes.is_empty() && matches_any_site(url, excludes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, extract::Query, routing::get};
    use std::collections::HashMap;

    #[test]
    fn parses_english_and_chinese_bing_rss_items_cleanly() {
        let xml = r#"<?xml version="1.0" encoding="utf-8" ?>
        <rss version="2.0"><channel>
          <title>Bing: OpenAI API pricing</title>
          <link>http://www.bing.com:80/search?q=OpenAI+API+pricing</link>
          <item>
            <title>Pricing | OpenAI API &amp; Docs</title>
            <link>https://developers.openai.com/api/docs/pricing</link>
            <description>Token costs for &lt;b&gt;GPT-6.3&lt;/b&gt; &amp; friends &#8212; official.</description>
            <pubDate>Sun, 20 Dec 2026 23:58:00 GMT</pubDate>
          </item>
          <item>
            <title><![CDATA[模型 & 价格 | DeepSeek]]></title>
            <link>https://api-docs.deepseek.com/zh-cn/quick_start/pricing/</link>
            <description>官方按量计费价格表</description>
            <pubDate>周一, 21 12月 2026 02:14:00 GMT</pubDate>
          </item>
          <item>
            <title>Ignored Bing Wrapper</title>
            <link>https://www.bing.com/search?q=foo</link>
            <description>skip me</description>
          </item>
          <item>
            <title>Unsafe URL</title>
            <link>file:///etc/passwd</link>
            <description>skip me</description>
          </item>
        </channel></rss>"#;

        let items = parse_bing_rss(xml).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "Pricing | OpenAI API & Docs");
        assert_eq!(items[0].url, "https://developers.openai.com/api/docs/pricing");
        assert_eq!(items[0].snippet, "Token costs for GPT-6.3 & friends — official.");
        assert_eq!(items[0].date.as_deref(), Some("2026-12-20"));
        assert_eq!(items[0].site_name.as_deref(), Some("developers.openai.com"));

        assert_eq!(items[1].title, "模型 & 价格 | DeepSeek");
        assert_eq!(items[1].date.as_deref(), Some("2026-12-21"));
        assert_eq!(items[1].site_name.as_deref(), Some("api-docs.deepseek.com"));
    }

    #[test]
    fn rewrites_site_and_date_operators_for_bing_rss() {
        let p = rewrite_query_for_bing_rss(
            r#"site:developers.openai.com -site:reddit.com "API pricing" after:2026-01-01 lang:en"#,
        );
        assert_eq!(p.include_sites, vec!["developers.openai.com"]);
        assert_eq!(p.exclude_sites, vec!["reddit.com"]);
        assert_eq!(p.effective_query, r#"openai "API pricing" 2026"#);
    }

    #[tokio::test]
    async fn fallback_search_ranks_included_sites_filters_excluded_and_paginates() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/search",
            get(|Query(params): Query<HashMap<String, String>>| async move {
                assert_eq!(params.get("format").map(String::as_str), Some("rss"));
                let body = r#"<?xml version="1.0" encoding="utf-8" ?><rss version="2.0"><channel>
                    <item><title>Reddit thread</title><link>https://www.reddit.com/r/openai/1</link><description>forum</description></item>
                    <item><title>Blog post</title><link>https://blog.example.com/pricing</link><description>third party</description></item>
                    <item><title>Official Pricing</title><link>https://developers.openai.com/api/docs/pricing</link><description>official</description><pubDate>Sun, 20 Dec 2026 23:58:00 GMT</pubDate></item>
                </channel></rss>"#;
                body.to_owned()
            }),
        );
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let raw = "site:developers.openai.com -site:reddit.com pricing";
        let parsed = rewrite_query_for_bing_rss(raw);
        let endpoint = format!("http://{addr}/search");
        let res = search_endpoints(&client, raw, &parsed, 5, &[endpoint.as_str()])
            .await
            .unwrap();
        task.abort();

        assert_eq!(res["provider"], "bing-rss");
        assert_eq!(res["query"], raw);
        let rows = res["results"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        // Official developers.openai.com result floated above blog.example.com; reddit.com excluded.
        assert_eq!(rows[0]["url"], "https://developers.openai.com/api/docs/pricing");
        assert_eq!(rows[0]["date"], "2026-12-20");
        assert_eq!(rows[1]["url"], "https://blog.example.com/pricing");
    }

    #[tokio::test]
    #[ignore]
    async fn live_keyless_bing_rss_search_returns_real_results() {
        let res = search(&SearchArgs {
            query: "OpenAI API pricing".into(),
            count: 5,
        })
        .await
        .unwrap();
        let rows = res["results"].as_array().unwrap();
        assert!(!rows.is_empty(), "expected live results: {res}");
        assert_eq!(res["provider"], "bing-rss");
    }
}
