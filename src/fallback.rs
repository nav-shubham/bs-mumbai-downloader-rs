use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use chrono::NaiveDate;
use indicatif::{ProgressBar, ProgressStyle};
use regex::Regex;
use reqwest::Client;
use scraper::{Html, Selector};
use tokio::io::AsyncWriteExt;

use crate::state::{get_target_filepath, is_already_downloaded};
use crate::telegram::PaperSpec;

pub const FALLBACK_INDEX_URL: &str = "https://dailyepaper.in/english-newspapers/";
const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
    AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

static DATE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{1,2}\s+[A-Za-z]{3}\s+\d{4})").unwrap());
static DRIVE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:drive|docs)\.google\.com/(?:file/d/|open\?id=)([A-Za-z0-9_-]+)").unwrap()
});
static CONFIRM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"confirm=([A-Za-z0-9_]+)").unwrap());
static CONFIRM_JSON_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""downloadUrl"\s*:\s*"[^"]*confirm=([A-Za-z0-9_]+)"#).unwrap());
static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Result of a fallback download attempt via dailyepaper.in.
#[derive(Debug, Clone)]
pub struct FallbackResult {
    pub paper_id: String,
    pub paper_name: String,
    pub normalized_date: String,
    pub file_path: PathBuf,
    pub already_existed: bool,
    pub source_url: String,
}

/// Candidate newspaper titles on dailyepaper.in for each supported `paper_id`.
/// Indian Express (`ie`) is not listed on dailyepaper.in.
pub fn fallback_paper_queries(paper_id: &str) -> Option<&'static [&'static str]> {
    match paper_id.trim().to_lowercase().as_str() {
        "bs" => Some(&["business standard"]),
        "mint" => Some(&["live mint", "mint"]),
        "hindu" => Some(&["the hindu"]),
        "et" => Some(&["economic times", "the economic times"]),
        "fe" => Some(&["financial express", "the financial express"]),
        _ => None,
    }
}

/// Convert `'DD Mon YYYY'` (e.g. `'11 Dec 2026'` or `'9 January 2026'`) to `'DD-MM-YYYY'`.
pub fn parse_fallback_date(date_str: &str) -> Option<String> {
    let cleaned = WS_RE.replace_all(date_str.trim(), " ");
    for fmt in ["%d %b %Y", "%d %B %Y"] {
        if let Ok(dt) = NaiveDate::parse_from_str(&cleaned, fmt) {
            return Some(dt.format("%d-%m-%Y").to_string());
        }
    }
    None
}

/// Find the best matching `(name, url)` entry from the dailyepaper.in index page.
pub fn match_fallback_paper<'a>(
    paper_id: &str,
    available_papers: &'a [(String, String)],
) -> Option<(&'a str, &'a str)> {
    let queries = fallback_paper_queries(paper_id)?;
    for query in queries {
        let q_lower = query.to_lowercase();
        for (name, url) in available_papers {
            if name.trim().to_lowercase() == q_lower {
                return Some((name.as_str(), url.as_str()));
            }
        }
        for (name, url) in available_papers {
            let name_lower = name.trim().to_lowercase();
            if name_lower.contains(&q_lower) && !name_lower.contains("analysis") {
                return Some((name.as_str(), url.as_str()));
            }
        }
    }
    None
}

fn normalize_name(text: &str) -> String {
    let replaced = text.replace('\u{00a0}', " ");
    WS_RE.replace_all(replaced.trim(), " ").to_string()
}

/// Parse newspaper `(name, page_url)` entries from the dailyepaper.in English index HTML.
/// Supports both the `.dep-news-card` card-grid layout and the legacy table layout.
pub fn parse_index_html(html: &str) -> Vec<(String, String)> {
    let doc = Html::parse_document(html);
    let mut papers = Vec::new();

    // New card-grid layout (.dep-news-card)
    let card_sel = Selector::parse("div.dep-news-card").unwrap();
    let link_sel = Selector::parse("a[href]").unwrap();
    let div_sel = Selector::parse("div").unwrap();

    for card in doc.select(&card_sel) {
        let url = card
            .select(&link_sel)
            .next()
            .and_then(|a| a.value().attr("href"))
            .unwrap_or("")
            .to_string();
        if url.is_empty() {
            continue;
        }

        // Collect direct/nested div text excluding text inside <a> tags, keeping the last non-empty one.
        let mut last_name = String::new();
        for div in card.select(&div_sel) {
            let text: String = div
                .children()
                .filter_map(|child| child.value().as_text().map(|t| t.text.as_ref()))
                .collect();
            let norm = normalize_name(&text);
            if !norm.is_empty() {
                last_name = norm;
            }
        }
        if !last_name.is_empty() {
            papers.push((last_name, url));
        }
    }

    if !papers.is_empty() {
        return papers;
    }

    // Legacy table layout (<td> + .wptb-text-container + <a>)
    let td_sel = Selector::parse("td").unwrap();
    let text_sel = Selector::parse("div.wptb-text-container").unwrap();
    for td in doc.select(&td_sel) {
        let Some(url) = td
            .select(&link_sel)
            .next()
            .and_then(|a| a.value().attr("href"))
        else {
            continue;
        };
        let raw_name: String = td.select(&text_sel).flat_map(|el| el.text()).collect();
        let name = normalize_name(&raw_name);
        if !name.is_empty() && !url.is_empty() {
            papers.push((name, url.to_string()));
        }
    }

    papers
}

/// Parse `(date_str, drive_url, file_id)` edition entries from an individual paper's HTML page.
pub fn parse_editions_html(html: &str) -> Vec<(String, String, String)> {
    let mut links: Vec<(String, String, String)> = Vec::new();
    let mut current_date: Option<String> = None;

    // Walk document tokens in order using html5ever/scraper tree traversal so behavior
    // mirrors Python's streaming HTMLParser.
    let doc = Html::parse_document(html);
    for node in doc.root_element().descendants() {
        match node.value() {
            scraper::node::Node::Text(text) => {
                let clean = text.text.trim();
                if let Some(caps) = DATE_RE.captures(clean) {
                    current_date = Some(caps[1].to_string());
                }
            }
            scraper::node::Node::Element(el) if el.name() == "a" => {
                if let Some(date_str) = current_date.as_deref()
                    && let Some(href) = el.attr("href")
                    && let Some(caps) = DRIVE_RE.captures(href)
                {
                    let file_id = caps[1].to_string();
                    if !links.iter().any(|(d, _, _)| d == date_str) {
                        links.push((date_str.to_string(), href.to_string(), file_id));
                    }
                    current_date = None;
                }
            }
            _ => {}
        }
    }

    links
}

fn build_http_client() -> Result<Client> {
    Client::builder()
        .user_agent(DEFAULT_USER_AGENT)
        .cookie_store(true)
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .context("failed to build HTTP client for fallback")
}

async fn download_from_gdrive(client: &Client, file_id: &str, dest_path: &Path) -> Result<()> {
    let url = format!("https://drive.google.com/uc?export=download&id={file_id}");
    let mut resp = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("failed to request Google Drive file {file_id}"))?;

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    if content_type.contains("text/html") {
        let html_text = resp
            .text()
            .await
            .context("failed to read Google Drive confirmation page")?;

        let confirm_code = CONFIRM_RE
            .captures(&html_text)
            .or_else(|| CONFIRM_JSON_RE.captures(&html_text))
            .map(|c| c[1].to_string());

        if let Some(code) = confirm_code {
            let dl_url =
                format!("https://drive.google.com/uc?export=download&confirm={code}&id={file_id}");
            resp = client
                .get(&dl_url)
                .send()
                .await
                .context("failed to follow Google Drive confirmation URL")?;
        } else if html_text.contains("Quota exceeded")
            || html_text.contains("too many users have viewed")
        {
            return Err(anyhow!(
                "Google Drive download quota exceeded for this file."
            ));
        } else {
            return Err(anyhow!(
                "Google Drive returned an HTML warning or error page instead of PDF."
            ));
        }
    }

    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = dest_path.with_extension("tmp");
    let _ = fs::remove_file(&tmp_path);

    let total_size = resp.content_length().unwrap_or(0);
    let pb = if total_size > 0 {
        let bar = ProgressBar::new(total_size);
        let style = ProgressStyle::with_template(
            "{spinner:.cyan} Fallback {msg} [{bar:36.cyan/blue}] {bytes}/{total_bytes} ({bytes_per_sec})",
        )
        .unwrap_or_else(|_| ProgressStyle::default_bar());
        bar.set_style(style);
        bar
    } else {
        ProgressBar::new_spinner()
    };
    pb.set_message(
        dest_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string(),
    );

    let mut file = tokio::fs::File::create(&tmp_path)
        .await
        .with_context(|| format!("failed to create temp file '{}'", tmp_path.display()))?;

    let mut download_err: Option<anyhow::Error> = None;
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if let Err(e) = file.write_all(&chunk).await {
                    download_err = Some(e.into());
                    break;
                }
                pb.inc(chunk.len() as u64);
            }
            Ok(None) => break,
            Err(e) => {
                download_err = Some(e.into());
                break;
            }
        }
    }

    let _ = file.flush().await;
    drop(file);
    pb.finish_and_clear();

    if let Some(e) = download_err {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    // Validate PDF magic header
    let data_head = fs::read(&tmp_path).unwrap_or_default();
    if data_head.is_empty() {
        let _ = fs::remove_file(&tmp_path);
        return Err(anyhow!("Empty file downloaded."));
    }
    if data_head.len() < 4 || &data_head[..4] != b"%PDF" {
        let snippet = String::from_utf8_lossy(&data_head[..data_head.len().min(2048)]);
        let _ = fs::remove_file(&tmp_path);
        if snippet.contains("Quota exceeded") {
            return Err(anyhow!(
                "Google Drive download quota exceeded for this file."
            ));
        }
        return Err(anyhow!("Downloaded content is not a valid PDF file."));
    }

    if dest_path.exists() {
        let _ = fs::remove_file(dest_path);
    }
    fs::rename(&tmp_path, dest_path)?;
    Ok(())
}

/// Attempt to download missing papers from dailyepaper.in.
pub async fn download_via_dailyepaper(
    specs: &[PaperSpec],
    target_folder: &Path,
    target_date: Option<&str>,
    force: bool,
) -> Vec<FallbackResult> {
    let mut supported = Vec::new();
    for s in specs {
        if fallback_paper_queries(&s.paper_id).is_some() {
            supported.push(s);
        } else {
            println!(
                "Fallback skipped for {}: not available on dailyepaper.in.",
                s.name
            );
        }
    }
    if supported.is_empty() {
        return Vec::new();
    }

    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Fallback Error: {e}");
            return Vec::new();
        }
    };

    let index_html = match client
        .get(FALLBACK_INDEX_URL)
        .timeout(Duration::from_secs(15))
        .send()
        .await
    {
        Ok(r) => match r.text().await {
            Ok(t) => t,
            Err(e) => {
                eprintln!("Fallback Error: Could not read {FALLBACK_INDEX_URL}: {e}");
                return Vec::new();
            }
        },
        Err(e) => {
            eprintln!("Fallback Error: Could not fetch {FALLBACK_INDEX_URL}: {e}");
            return Vec::new();
        }
    };

    let available = parse_index_html(&index_html);
    if available.is_empty() {
        eprintln!("Fallback Warning: No newspapers found on dailyepaper.in index page.");
        return Vec::new();
    }

    let mut results = Vec::new();
    for spec in supported {
        let Some((remote_name, paper_url)) = match_fallback_paper(&spec.paper_id, &available)
        else {
            eprintln!(
                "Fallback Not Found: {} is not listed on dailyepaper.in.",
                spec.name
            );
            continue;
        };

        let paper_html = match client
            .get(paper_url)
            .timeout(Duration::from_secs(15))
            .send()
            .await
        {
            Ok(r) => match r.text().await {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("Fallback Error: Failed to read {remote_name} page: {e}");
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Fallback Error: Failed to load {remote_name} page: {e}");
                continue;
            }
        };

        let editions = parse_editions_html(&paper_html);
        if editions.is_empty() {
            eprintln!(
                "Fallback Not Found: No edition links found for {}.",
                spec.name
            );
            continue;
        }

        let chosen = editions
            .into_iter()
            .find_map(|(raw_date, drive_url, file_id)| {
                let norm = parse_fallback_date(&raw_date)?;
                if target_date.is_none() || target_date == Some(norm.as_str()) {
                    Some((norm, drive_url, file_id))
                } else {
                    None
                }
            });

        let Some((norm_date, drive_url, file_id)) = chosen else {
            eprintln!(
                "Fallback Not Found: No {} edition for {} on dailyepaper.in.",
                spec.name,
                target_date.unwrap_or("latest")
            );
            continue;
        };

        let dest_path = get_target_filepath(target_folder, &spec.filename_pattern, &norm_date);
        if is_already_downloaded(&dest_path) && !force {
            results.push(FallbackResult {
                paper_id: spec.paper_id.clone(),
                paper_name: spec.name.clone(),
                normalized_date: norm_date,
                file_path: dest_path,
                already_existed: true,
                source_url: drive_url,
            });
            continue;
        }

        println!(
            "Fallback Downloading: {} ({norm_date}) via dailyepaper.in...",
            spec.name
        );
        match download_from_gdrive(&client, &file_id, &dest_path).await {
            Ok(()) if is_already_downloaded(&dest_path) => {
                results.push(FallbackResult {
                    paper_id: spec.paper_id.clone(),
                    paper_name: spec.name.clone(),
                    normalized_date: norm_date,
                    file_path: dest_path,
                    already_existed: false,
                    source_url: drive_url,
                });
            }
            Ok(()) => {
                eprintln!(
                    "Fallback Failed: Downloaded file invalid for {} ({norm_date}).",
                    spec.name
                );
            }
            Err(e) => {
                eprintln!(
                    "Fallback Failed: Could not download {} ({norm_date}): {e}",
                    spec.name
                );
            }
        }
    }

    results
}
