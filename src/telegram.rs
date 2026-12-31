use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, NaiveDate, Utc};
use grammers_client::media::Media;
use grammers_client::{Client, SenderPool, SignInError, tl};
use grammers_session::Session;
use grammers_session::storages::SqliteSession;
use grammers_session::types::{DcOption, PeerAuth, PeerId, PeerRef};
use regex::Regex;
use tokio::task::JoinHandle;

use crate::config::AppConfig;

static DMY_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{1,2})[.\-_\s/~](\d{1,2})[.\-_\s/~](\d{2,4})").unwrap());
static YMD_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4})[.\-_\s/~](\d{1,2})[.\-_\s/~](\d{1,2})").unwrap());
static YMD_COMPACT_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4})(0[1-9]|1[0-2])(0[1-9]|[12]\d|3[01])").unwrap());

static BS_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(bs|business[\s._-]*standard)").unwrap());
static IE_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(ie|indian[\s._-]*express|the[\s._-]*indian[\s._-]*express)").unwrap()
});
static MINT_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(mint|livemint|live[\s._-]*mint)").unwrap());
static HINDU_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(th|the[\s._-]*hindu|hindu)").unwrap());
static ET_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(et|economic[\s._-]*times|the[\s._-]*economic[\s._-]*times)").unwrap()
});
static FE_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(fe|financial[\s._-]*express|the[\s._-]*financial[\s._-]*express)").unwrap()
});

/// Specification for discovering and saving a specific newspaper edition.
#[derive(Debug, Clone)]
pub struct PaperSpec {
    pub paper_id: String,
    pub name: String,
    pub publisher_pattern: String,
    pub filename_pattern: String,
    pub edition_keyword: String,
    pub channel: Option<String>,
    pub scan_limit: Option<usize>,
}

/// Pure message metadata used for filtering (enables deterministic unit tests).
#[derive(Debug, Clone)]
pub struct CandidateMessage {
    pub id: i32,
    pub filename: String,
    pub caption: String,
    pub has_document: bool,
    pub date: Option<DateTime<Utc>>,
    pub file_size: u64,
}

/// Matched edition metadata returned by pure filtering.
#[derive(Debug, Clone)]
pub struct CandidateMatch {
    pub message_id: i32,
    pub normalized_date: String,
    pub filename: String,
    pub caption: String,
    pub has_publisher_keyword: bool,
    pub file_size: u64,
}

/// Metadata required to download a Telegram document via `upload.getFile`.
#[derive(Debug, Clone)]
pub struct DocumentRef {
    pub id: i64,
    pub access_hash: i64,
    pub file_reference: Vec<u8>,
    pub dc_id: i32,
    pub size: u64,
}

impl DocumentRef {
    pub fn to_input_location(&self) -> tl::enums::InputFileLocation {
        tl::types::InputDocumentFileLocation {
            id: self.id,
            access_hash: self.access_hash,
            file_reference: self.file_reference.clone(),
            thumb_size: String::new(),
        }
        .into()
    }
}

/// Matched Telegram message ready for downloading.
#[derive(Debug, Clone)]
pub struct EditionMatch {
    pub peer: PeerRef,
    pub message_id: i32,
    pub normalized_date: String,
    pub filename: String,
    pub caption: String,
    pub file_size: u64,
    pub document: DocumentRef,
}

/// Active Telegram session, client, and sender-pool runner task.
pub struct TelegramSession {
    pub client: Client,
    pub session: Arc<SqliteSession>,
    pub api_id: i32,
    runner_task: JoinHandle<()>,
}

impl TelegramSession {
    pub fn snapshot_dc_options(&self) -> Result<(i32, HashMap<i32, DcOption>)> {
        let home_dc = self
            .session
            .home_dc_id()
            .context("failed to read home DC ID from session")?;
        let mut dc_options = HashMap::new();
        for dc_id in 1..=5 {
            if let Some(opt) = self
                .session
                .dc_option(dc_id)
                .with_context(|| format!("failed to read DC option {dc_id}"))?
            {
                dc_options.insert(dc_id, opt);
            }
        }
        Ok((home_dc, dc_options))
    }

    pub async fn disconnect(self) {
        self.client.disconnect();
        let _ = self.runner_task.await;
    }
}

/// Check if a regex matches with ASCII alphanumeric boundaries (equivalent to
/// `(?<![a-zA-Z0-9])...(?![a-zA-Z0-9])` without lookarounds).
pub fn is_word_bounded_match(regex: &Regex, text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut offset = 0;
    while offset <= bytes.len() {
        let Some(m) = regex.find(&text[offset..]) else {
            return false;
        };
        let abs_start = offset + m.start();
        let abs_end = offset + m.end();

        let left_ok = abs_start == 0 || !bytes[abs_start - 1].is_ascii_alphanumeric();
        let right_ok = abs_end == bytes.len() || !bytes[abs_end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }

        // Advance by one UTF-8 character past the match start to avoid missing overlapping starts.
        let step = text[abs_start..]
            .chars()
            .next()
            .map(|c| c.len_utf8())
            .unwrap_or(1);
        offset = abs_start + step;
    }
    false
}

/// Find the first match of `regex` that is not adjacent to ASCII digits (equivalent to
/// `(?<!\d)...(?!\d)` without lookarounds).
fn find_digit_bounded_captures<'t>(regex: &Regex, text: &'t str) -> Vec<regex::Captures<'t>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut offset = 0;
    while offset <= bytes.len() {
        let Some(caps) = regex.captures(&text[offset..]) else {
            break;
        };
        let m = caps.get(0).unwrap();
        let abs_start = offset + m.start();
        let abs_end = offset + m.end();

        let left_ok = abs_start == 0 || !bytes[abs_start - 1].is_ascii_digit();
        let right_ok = abs_end == bytes.len() || !bytes[abs_end].is_ascii_digit();
        if left_ok && right_ok {
            out.push(caps);
            offset = if abs_end > abs_start {
                abs_end
            } else {
                abs_start + 1
            };
        } else {
            let step = text[abs_start..]
                .chars()
                .next()
                .map(|c| c.len_utf8())
                .unwrap_or(1);
            offset = abs_start + step;
        }
    }
    out
}

/// Compile or retrieve a publisher regex pattern for a keyword/alias.
pub fn get_publisher_regex(publisher_keyword: &str) -> Option<Regex> {
    let pk = publisher_keyword.trim().to_lowercase();
    if pk.is_empty() {
        return None;
    }
    match pk.as_str() {
        "bs" => Some(BS_PATTERN.clone()),
        "ie" | "express" | "indian express" | "indian_express" => Some(IE_PATTERN.clone()),
        "mint" | "livemint" | "live mint" | "live_mint" | "live-mint" => Some(MINT_PATTERN.clone()),
        "hindu" | "th" | "the hindu" | "the_hindu" | "the-hindu" => Some(HINDU_PATTERN.clone()),
        "et" | "economic times" | "economic_times" | "economic-times" | "the economic times" => {
            Some(ET_PATTERN.clone())
        }
        "fe"
        | "financial express"
        | "financial_express"
        | "financial-express"
        | "the financial express" => Some(FE_PATTERN.clone()),
        _ => Regex::new(&format!("(?i){}", regex::escape(publisher_keyword))).ok(),
    }
}

/// Normalize day, month, year strings into `DD-MM-YYYY`.
pub fn normalize_dmy(day_str: &str, month_str: &str, year_str: &str) -> Option<String> {
    let day: u32 = day_str.parse().ok()?;
    let month: u32 = month_str.parse().ok()?;
    let mut year: i32 = year_str.parse().ok()?;
    if year < 100 {
        year += 2000;
    }
    let valid = NaiveDate::from_ymd_opt(year, month, day)?;
    Some(valid.format("%d-%m-%Y").to_string())
}

/// Normalize year, month, day strings into `DD-MM-YYYY`.
pub fn normalize_ymd(year_str: &str, month_str: &str, day_str: &str) -> Option<String> {
    let year: i32 = year_str.parse().ok()?;
    let month: u32 = month_str.parse().ok()?;
    let day: u32 = day_str.parse().ok()?;
    let valid = NaiveDate::from_ymd_opt(year, month, day)?;
    Some(valid.format("%d-%m-%Y").to_string())
}

/// Extract and normalize publication date from filename, caption, or fallback timestamp.
pub fn extract_date(
    filename: &str,
    caption: &str,
    fallback_datetime: Option<DateTime<Utc>>,
) -> Option<String> {
    for text in [filename, caption] {
        if text.is_empty() {
            continue;
        }

        // Try DD-MM-YYYY first (standard Indian newspaper format)
        for caps in find_digit_bounded_captures(&DMY_REGEX, text) {
            if let Some(norm) = normalize_dmy(&caps[1], &caps[2], &caps[3]) {
                return Some(norm);
            }
        }

        // Try YYYY-MM-DD
        for caps in find_digit_bounded_captures(&YMD_REGEX, text) {
            if let Some(norm) = normalize_ymd(&caps[1], &caps[2], &caps[3]) {
                return Some(norm);
            }
        }

        // Try compact YYYYMMDD
        for caps in find_digit_bounded_captures(&YMD_COMPACT_REGEX, text) {
            if let Some(norm) = normalize_ymd(&caps[1], &caps[2], &caps[3]) {
                return Some(norm);
            }
        }
    }

    fallback_datetime.map(|dt| dt.format("%d-%m-%Y").to_string())
}

/// Pure single-pass filtering of messages for a single newspaper edition.
pub fn find_edition_in_messages(
    messages: impl IntoIterator<Item = CandidateMessage>,
    edition_keyword: &str,
    publisher_keyword: &str,
    target_date: Option<&str>,
) -> Option<CandidateMatch> {
    let ed_re = Regex::new(&format!("(?i){}", regex::escape(edition_keyword))).ok()?;
    let pub_re = get_publisher_regex(publisher_keyword);

    for msg in messages {
        if !msg.has_document {
            continue;
        }
        let haystack = format!("{} {}", msg.filename, msg.caption);
        if !ed_re.is_match(&haystack) {
            continue;
        }
        if let Some(ref re) = pub_re
            && !is_word_bounded_match(re, &haystack)
        {
            continue;
        }
        let Some(msg_date) = extract_date(&msg.filename, &msg.caption, msg.date) else {
            continue;
        };
        if let Some(target) = target_date
            && msg_date != target
        {
            continue;
        }
        return Some(CandidateMatch {
            message_id: msg.id,
            normalized_date: msg_date,
            filename: msg.filename,
            caption: msg.caption,
            has_publisher_keyword: true,
            file_size: msg.file_size,
        });
    }
    None
}

/// Pure single-pass filtering of messages for multiple newspaper editions.
pub fn find_editions_in_messages(
    messages: impl IntoIterator<Item = CandidateMessage>,
    papers: &[PaperSpec],
    target_date: Option<&str>,
) -> HashMap<String, CandidateMatch> {
    let specs: Vec<(&PaperSpec, Regex, Option<Regex>)> = papers
        .iter()
        .filter_map(|p| {
            let ed_re = Regex::new(&format!("(?i){}", regex::escape(&p.edition_keyword))).ok()?;
            let pub_re = get_publisher_regex(&p.publisher_pattern)
                .or_else(|| Regex::new(&format!("(?i){}", p.publisher_pattern)).ok());
            Some((p, ed_re, pub_re))
        })
        .collect();

    let mut needed: HashSet<String> = specs.iter().map(|(p, _, _)| p.paper_id.clone()).collect();
    let mut found = HashMap::new();

    for msg in messages {
        if !msg.has_document {
            continue;
        }
        let haystack = format!("{} {}", msg.filename, msg.caption);

        for (spec, ed_re, pub_re) in &specs {
            if !needed.contains(&spec.paper_id) {
                continue;
            }
            if !ed_re.is_match(&haystack) {
                continue;
            }
            if let Some(re) = pub_re
                && !is_word_bounded_match(re, &haystack)
            {
                continue;
            }
            let Some(msg_date) = extract_date(&msg.filename, &msg.caption, msg.date) else {
                continue;
            };
            if let Some(target) = target_date
                && msg_date != target
            {
                continue;
            }
            found.insert(
                spec.paper_id.clone(),
                CandidateMatch {
                    message_id: msg.id,
                    normalized_date: msg_date,
                    filename: msg.filename.clone(),
                    caption: msg.caption.clone(),
                    has_publisher_keyword: true,
                    file_size: msg.file_size,
                },
            );
            needed.remove(&spec.paper_id);
        }

        if needed.is_empty() {
            break;
        }
    }

    found
}

/// Normalize the session SQLite file path (appends `.session` if no extension).
pub fn resolve_session_file(session_path: &Path) -> PathBuf {
    if session_path.extension().is_some() {
        session_path.to_path_buf()
    } else {
        let mut p = session_path.to_path_buf();
        let file_name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("bs_downloader");
        p.set_file_name(format!("{file_name}.session"));
        p
    }
}

fn prompt(message: &str) -> Result<String> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(message.as_bytes())?;
    stdout.flush()?;

    let mut stdin = io::stdin().lock();
    let mut line = String::new();
    stdin.read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Connect to Telegram using `SqliteSession` and run interactive login if unauthorized.
pub async fn connect_and_authorize(config: &AppConfig) -> Result<TelegramSession> {
    let session_file = resolve_session_file(&config.telegram.session_path);
    if let Some(parent) = session_file.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!("failed to create session directory '{}'", parent.display())
        })?;
    }

    let session = Arc::new(
        SqliteSession::open(&session_file)
            .await
            .with_context(|| format!("failed to open session '{}'", session_file.display()))?,
    );

    let SenderPool { runner, handle, .. } =
        SenderPool::new(Arc::clone(&session), config.telegram.api_id);
    let client = Client::new(handle);
    let runner_task = tokio::spawn(runner.run());

    let authorized = client
        .is_authorized()
        .await
        .context("failed to check Telegram authorization state")?;

    if !authorized {
        println!("Telegram session is not authorized yet. Starting interactive login...");
        let phone = prompt("Enter your phone number (international format, e.g. +91...): ")?;
        if phone.is_empty() {
            client.disconnect();
            let _ = runner_task.await;
            return Err(anyhow!("phone number cannot be empty"));
        }

        let token = client
            .request_login_code(&phone, &config.telegram.api_hash)
            .await
            .context("failed to request login code from Telegram")?;

        let code = prompt("Enter the login code you received: ")?;
        let sign_in_result = client.sign_in(&token, &code).await;
        match sign_in_result {
            Ok(_) => {}
            Err(SignInError::PasswordRequired(password_token)) => {
                let hint = password_token.hint().unwrap_or("none");
                let password = prompt(&format!(
                    "Two-Step Verification enabled. Enter your 2FA password (hint: {hint}): "
                ))?;
                client
                    .check_password(password_token, password)
                    .await
                    .context("2FA password verification failed")?;
            }
            Err(e) => {
                client.disconnect();
                let _ = runner_task.await;
                return Err(anyhow!("Telegram sign-in failed: {e}"));
            }
        }
        println!(
            "Signed in successfully! Session saved to {}",
            session_file.display()
        );
    }

    Ok(TelegramSession {
        client,
        session,
        api_id: config.telegram.api_id,
        runner_task,
    })
}

/// Extract bare channel ID from a numeric Telegram ID (strips `-100` prefix when present).
pub fn parse_numeric_channel_id(channel_ref: &str) -> Option<i64> {
    let trimmed = channel_ref.trim();
    if trimmed.is_empty() {
        return None;
    }
    let is_numeric = trimmed
        .strip_prefix('-')
        .unwrap_or(trimmed)
        .chars()
        .all(|c| c.is_ascii_digit());
    if !is_numeric {
        return None;
    }
    if let Some(stripped) = trimmed.strip_prefix("-100") {
        stripped.parse::<i64>().ok()
    } else if let Some(stripped) = trimmed.strip_prefix('-') {
        stripped.parse::<i64>().ok()
    } else {
        trimmed.parse::<i64>().ok()
    }
}

/// Resolve a channel username or numeric channel ID (`-100...`) to a `PeerRef`.
///
/// For numeric IDs, calls `messages.getDialogs` directly (avoiding `iter_dialogs()`'s
/// per-channel SQLite `set_update_state` writes, which are slow and can fail on NTFS/WSL).
pub async fn resolve_channel(client: &Client, channel_ref: &str) -> Result<PeerRef> {
    let trimmed = channel_ref.trim();
    if let Some(bare_id) = parse_numeric_channel_id(trimmed) {
        log::debug!("Resolving numeric channel ID '{trimmed}' (bare ID {bare_id}) via dialogs...");
        let mut offset_date = 0i32;
        let mut offset_id = 0i32;
        let mut offset_peer = tl::enums::InputPeer::Empty;
        let mut exclude_pinned = false;

        for _page in 0..20 {
            let res = client
                .invoke(&tl::functions::messages::GetDialogs {
                    exclude_pinned,
                    folder_id: None,
                    offset_date,
                    offset_id,
                    offset_peer: offset_peer.clone(),
                    limit: 100,
                    hash: 0,
                })
                .await
                .context("failed to fetch Telegram dialogs")?;

            let (dialogs, messages, users, chats, is_last) = match res {
                tl::enums::messages::Dialogs::Dialogs(d) => {
                    (d.dialogs, d.messages, d.users, d.chats, true)
                }
                tl::enums::messages::Dialogs::Slice(d) => {
                    let last = d.dialogs.len() < 100;
                    (d.dialogs, d.messages, d.users, d.chats, last)
                }
                tl::enums::messages::Dialogs::NotModified(_) => break,
            };

            let mut peer_refs: HashMap<PeerId, PeerRef> = HashMap::new();
            for u in users {
                if let tl::enums::User::User(user) = u {
                    let id = PeerId::user_unchecked(user.id);
                    let auth = PeerAuth::from_hash(user.access_hash.unwrap_or(0));
                    peer_refs.insert(id, PeerRef { id, auth });
                }
            }
            for c in chats {
                match c {
                    tl::enums::Chat::Channel(ch) => {
                        let id = PeerId::channel_unchecked(ch.id);
                        let auth = PeerAuth::from_hash(ch.access_hash.unwrap_or(0));
                        let pref = PeerRef { id, auth };
                        if ch.id == bare_id {
                            log::debug!("Matched channel '{}' (id={})", ch.title, ch.id);
                            return Ok(pref);
                        }
                        peer_refs.insert(id, pref);
                    }
                    tl::enums::Chat::ChannelForbidden(ch) => {
                        let id = PeerId::channel_unchecked(ch.id);
                        let auth = PeerAuth::from_hash(ch.access_hash);
                        let pref = PeerRef { id, auth };
                        if ch.id == bare_id {
                            log::debug!("Matched channel '{}' (id={})", ch.title, ch.id);
                            return Ok(pref);
                        }
                        peer_refs.insert(id, pref);
                    }
                    tl::enums::Chat::Chat(ch) => {
                        let id = PeerId::chat_unchecked(ch.id);
                        let pref = PeerRef {
                            id,
                            auth: PeerAuth::default(),
                        };
                        if ch.id == bare_id {
                            log::debug!("Matched chat '{}' (id={})", ch.title, ch.id);
                            return Ok(pref);
                        }
                        peer_refs.insert(id, pref);
                    }
                    _ => {}
                }
            }

            if is_last || dialogs.is_empty() {
                break;
            }

            let mut msg_dates: HashMap<i32, i32> = HashMap::new();
            for m in messages {
                match m {
                    tl::enums::Message::Message(msg) => {
                        msg_dates.insert(msg.id, msg.date);
                    }
                    tl::enums::Message::Service(msg) => {
                        msg_dates.insert(msg.id, msg.date);
                    }
                    _ => {}
                }
            }

            exclude_pinned = true;
            if let Some(last_dialog) = dialogs.iter().rev().find_map(|d| match d {
                tl::enums::Dialog::Dialog(inner) => Some(inner),
                _ => None,
            }) {
                let last_pid = PeerId::from(last_dialog.peer.clone());
                if let Some(pref) = peer_refs.get(&last_pid) {
                    offset_peer = (*pref).into();
                    offset_id = last_dialog.top_message;
                    if let Some(&date) = msg_dates.get(&last_dialog.top_message) {
                        offset_date = date;
                    }
                } else {
                    break;
                }
            } else {
                break;
            }
        }

        return Err(anyhow!(
            "Channel with numeric ID '{trimmed}' (bare ID {bare_id}) was not found in account dialogs"
        ));
    }

    let username = trimmed.trim_start_matches('@');
    log::debug!("Resolving channel username '@{username}'...");
    let peer = client
        .resolve_username(username)
        .await
        .with_context(|| format!("failed to resolve username '@{username}'"))?
        .ok_or_else(|| anyhow!("channel '@{username}' not found"))?;
    let peer_ref = peer
        .to_ref()
        .await
        .map_err(|e| anyhow!("failed to build peer ref for '@{username}': {e}"))?
        .ok_or_else(|| anyhow!("missing access hash for '@{username}'"))?;
    Ok(peer_ref)
}

/// Extract `DocumentRef` from a `grammers_client::media::Media`.
pub fn extract_document_ref(media: &Media) -> Option<(String, DocumentRef)> {
    let Media::Document(doc) = media else {
        return None;
    };
    let Some(tl::enums::Document::Document(raw_doc)) = doc.raw.document.as_ref() else {
        return None;
    };
    let filename = doc.name().unwrap_or("").to_string();
    let doc_ref = DocumentRef {
        id: raw_doc.id,
        access_hash: raw_doc.access_hash,
        file_reference: raw_doc.file_reference.clone(),
        dc_id: raw_doc.dc_id,
        size: raw_doc.size as u64,
    };
    Some((filename, doc_ref))
}

/// Scan recent channel messages once for all requested `PaperSpec`s.
pub async fn find_editions(
    client: &Client,
    channel_name: &str,
    papers: &[PaperSpec],
    limit: usize,
    target_date: Option<&str>,
) -> Result<HashMap<String, EditionMatch>> {
    let peer = resolve_channel(client, channel_name).await?;

    let specs: Vec<(&PaperSpec, Regex, Option<Regex>)> = papers
        .iter()
        .filter_map(|p| {
            let ed_re = Regex::new(&format!("(?i){}", regex::escape(&p.edition_keyword))).ok()?;
            let pub_re = get_publisher_regex(&p.publisher_pattern)
                .or_else(|| Regex::new(&format!("(?i){}", p.publisher_pattern)).ok());
            Some((p, ed_re, pub_re))
        })
        .collect();

    let mut needed: HashSet<String> = specs.iter().map(|(p, _, _)| p.paper_id.clone()).collect();
    let mut found = HashMap::new();

    let mut iter = client.iter_messages(peer).limit(limit);
    let mut scanned = 0usize;
    let mut docs = 0usize;

    while let Some(msg) = iter
        .next()
        .await
        .with_context(|| format!("failed to scan messages in '{channel_name}'"))?
    {
        scanned += 1;
        let Some(media) = msg.media() else {
            continue;
        };
        let Some((filename, doc_ref)) = extract_document_ref(&media) else {
            continue;
        };
        docs += 1;

        let caption = msg.text().to_string();
        let haystack = format!("{filename} {caption}");
        let msg_dt = DateTime::from_timestamp(msg.date().as_second(), 0);

        for (spec, ed_re, pub_re) in &specs {
            if !needed.contains(&spec.paper_id) {
                continue;
            }
            if !ed_re.is_match(&haystack) {
                continue;
            }
            if let Some(re) = pub_re
                && !is_word_bounded_match(re, &haystack)
            {
                continue;
            }
            let Some(msg_date) = extract_date(&filename, &caption, msg_dt) else {
                continue;
            };
            if let Some(target) = target_date
                && msg_date != target
            {
                continue;
            }

            log::info!(
                "Found matching edition for {} ({}): Date={}, File='{}', Size={:.2} MB, DC={}",
                spec.name,
                spec.paper_id,
                msg_date,
                if filename.is_empty() {
                    "[Unnamed document]"
                } else {
                    &filename
                },
                doc_ref.size as f64 / (1024.0 * 1024.0),
                doc_ref.dc_id,
            );

            found.insert(
                spec.paper_id.clone(),
                EditionMatch {
                    peer,
                    message_id: msg.id(),
                    normalized_date: msg_date,
                    filename: filename.clone(),
                    caption: caption.clone(),
                    file_size: doc_ref.size,
                    document: doc_ref.clone(),
                },
            );
            needed.remove(&spec.paper_id);
        }

        if needed.is_empty() {
            log::debug!("Found all requested papers; finishing scan early.");
            break;
        }
    }

    log::debug!(
        "Scan complete for '{channel_name}': scanned {scanned} messages ({docs} documents), found {}/{} requested papers.",
        found.len(),
        papers.len()
    );

    Ok(found)
}
