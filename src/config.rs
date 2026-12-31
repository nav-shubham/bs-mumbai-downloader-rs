use std::collections::HashMap;
use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde::{Deserialize, Deserializer};

pub const ALL_PAPER_IDS: &[&str] = &["bs", "ie", "mint", "hindu", "et", "fe"];
pub const DEFAULT_CONNECTIONS: usize = 8;
pub const MAX_CONNECTIONS: usize = 20;

static PAPER_ALIASES: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        ("bs", "bs"),
        ("business standard", "bs"),
        ("business_standard", "bs"),
        ("business-standard", "bs"),
        ("ie", "ie"),
        ("express", "ie"),
        ("indian express", "ie"),
        ("indian_express", "ie"),
        ("indian-express", "ie"),
        ("mint", "mint"),
        ("livemint", "mint"),
        ("live mint", "mint"),
        ("live_mint", "mint"),
        ("live-mint", "mint"),
        ("hindu", "hindu"),
        ("th", "hindu"),
        ("the hindu", "hindu"),
        ("the_hindu", "hindu"),
        ("the-hindu", "hindu"),
        ("et", "et"),
        ("economic times", "et"),
        ("economic_times", "et"),
        ("economic-times", "et"),
        ("the economic times", "et"),
        ("fe", "fe"),
        ("financial express", "fe"),
        ("financial_express", "fe"),
        ("financial-express", "fe"),
        ("the financial express", "fe"),
    ])
});

/// Normalize a paper identifier or alias into its canonical ID.
pub fn normalize_paper_id(paper: &str) -> String {
    let key = paper.trim().to_lowercase();
    PAPER_ALIASES
        .get(key.as_str())
        .map(|s| (*s).to_string())
        .unwrap_or(key)
}

/// Configuration loading or validation error.
#[derive(Debug, Clone)]
pub struct ConfigError(pub String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

#[derive(Debug, Clone)]
pub struct TelegramConfig {
    pub api_id: i32,
    pub api_hash: String,
    pub channel: String,
    pub session_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct DownloadConfig {
    pub target_folder: PathBuf,
    pub edition_keyword: String,
    pub publisher_keyword: String,
    pub scan_message_limit: usize,
    pub filename_pattern: String,
    pub auto_open: bool,
    pub papers: Vec<String>,
    pub ie_filename_pattern: String,
    pub mint_channel: String,
    pub mint_edition_keyword: String,
    pub mint_filename_pattern: String,
    pub hindu_channel: String,
    pub hindu_edition_keyword: String,
    pub hindu_filename_pattern: String,
    pub hindu_scan_message_limit: usize,
    pub et_channel: String,
    pub et_edition_keyword: String,
    pub et_filename_pattern: String,
    pub et_scan_message_limit: usize,
    pub fe_channel: String,
    pub fe_edition_keyword: String,
    pub fe_filename_pattern: String,
    pub fe_scan_message_limit: usize,
    pub fallback_enabled: bool,
    pub connections: usize,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub telegram: TelegramConfig,
    pub download: DownloadConfig,
    pub project_root: PathBuf,
    pub config_file_path: PathBuf,
}

#[derive(Debug, Default, Deserialize)]
struct RawConfig {
    #[serde(default)]
    telegram: RawTelegramConfig,
    #[serde(default)]
    download: RawDownloadConfig,
}

#[derive(Debug, Default, Deserialize)]
struct RawTelegramConfig {
    api_id: Option<toml::Value>,
    api_hash: Option<String>,
    channel: Option<String>,
    session_path: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawDownloadConfig {
    target_folder: Option<String>,
    edition_keyword: Option<String>,
    publisher_keyword: Option<String>,
    scan_message_limit: Option<usize>,
    filename_pattern: Option<String>,
    auto_open: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_papers")]
    papers: Option<Vec<String>>,
    ie_filename_pattern: Option<String>,
    mint_channel: Option<String>,
    mint_edition_keyword: Option<String>,
    mint_filename_pattern: Option<String>,
    hindu_channel: Option<String>,
    hindu_edition_keyword: Option<String>,
    hindu_filename_pattern: Option<String>,
    hindu_scan_message_limit: Option<usize>,
    et_channel: Option<String>,
    et_edition_keyword: Option<String>,
    et_filename_pattern: Option<String>,
    et_scan_message_limit: Option<usize>,
    fe_channel: Option<String>,
    fe_edition_keyword: Option<String>,
    fe_filename_pattern: Option<String>,
    fe_scan_message_limit: Option<usize>,
    fallback_enabled: Option<bool>,
    #[serde(rename = "fallback_newspaper_dir")]
    _fallback_newspaper_dir: Option<String>,
    connections: Option<usize>,
}

fn deserialize_papers<'de, D>(deserializer: D) -> Result<Option<Vec<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrVec {
        Str(String),
        Vec(Vec<String>),
    }

    let val = Option::<StringOrVec>::deserialize(deserializer)?;
    Ok(val.map(|v| match v {
        StringOrVec::Str(s) => s
            .split(',')
            .map(|p| p.trim().to_lowercase())
            .filter(|p| !p.is_empty())
            .collect(),
        StringOrVec::Vec(list) => list
            .into_iter()
            .map(|p| p.trim().to_lowercase())
            .filter(|p| !p.is_empty())
            .collect(),
    }))
}

/// Resolve the base directory relative to the executable location (never cwd).
///
/// Checks the executable's own directory first. If running from `dist/<os>/` or
/// `target/<profile>/`, also checks two levels up if `config.toml`, `.env`, or
/// `Cargo.toml` lives there.
pub fn resolve_base_dir() -> PathBuf {
    let Ok(exe) = env::current_exe() else {
        return PathBuf::from(".");
    };
    let exe = fs::canonicalize(&exe).unwrap_or(exe);
    resolve_base_dir_from_exe(&exe)
}

pub fn resolve_base_dir_from_exe(exe_path: &Path) -> PathBuf {
    let Some(exe_dir) = exe_path.parent() else {
        return PathBuf::from(".");
    };

    if exe_dir.join("config.toml").exists() || exe_dir.join(".env").exists() {
        return exe_dir.to_path_buf();
    }

    // Support binaries placed in <project>/dist/<os>/ or <project>/target/<profile>/
    if let (Some(parent), Some(grandparent)) =
        (exe_dir.parent(), exe_dir.parent().and_then(Path::parent))
    {
        let parent_name = parent
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        if (parent_name == "dist" || parent_name == "target")
            && (grandparent.join("config.toml").exists()
                || grandparent.join(".env").exists()
                || grandparent.join("Cargo.toml").exists())
        {
            return grandparent.to_path_buf();
        }
    }

    exe_dir.to_path_buf()
}

/// Load key-value pairs from a `.env` file into the process environment if not already set.
pub fn load_dotenv(dotenv_path: Option<&Path>, base_dir: &Path) {
    let candidate = match dotenv_path {
        Some(p) => p.to_path_buf(),
        None => base_dir.join(".env"),
    };
    if candidate.is_file() {
        let _ = dotenvy::from_path(&candidate);
    }
}

/// Ensure Telegram API credentials are configured with non-placeholder values.
pub fn validate_credentials(config: &AppConfig) -> Result<(), ConfigError> {
    if config.telegram.api_id == 0 || config.telegram.api_hash.trim().is_empty() {
        let env_path = config.project_root.join(".env");
        return Err(ConfigError(format!(
            "Telegram API credentials are not configured.\n\n\
             Please configure your credentials using either .env or config.toml:\n\n\
             Option 1 (Recommended): Set in '{}'\n   \
             TELEGRAM_API_ID=<your_api_id_number>\n   \
             TELEGRAM_API_HASH=\"<your_api_hash_string>\"\n\n\
             Option 2: Set in '{}'\n   \
             api_id = <your_api_id_number>\n   \
             api_hash = \"<your_api_hash_string>\"\n\n\
             Get your credentials from https://my.telegram.org/apps",
            env_path.display(),
            config.config_file_path.display()
        )));
    }
    Ok(())
}

/// Load configuration relative to the executable's location (or explicit `--config` path).
pub fn load_config(
    config_path: Option<&Path>,
    validate_auth: bool,
    dotenv_path: Option<&Path>,
    load_env: bool,
) -> Result<AppConfig, ConfigError> {
    let base_dir = resolve_base_dir();
    load_config_with_base(&base_dir, config_path, validate_auth, dotenv_path, load_env)
}

/// Load configuration with an explicit base directory (used by tests and `load_config`).
pub fn load_config_with_base(
    base_dir: &Path,
    config_path: Option<&Path>,
    validate_auth: bool,
    dotenv_path: Option<&Path>,
    load_env: bool,
) -> Result<AppConfig, ConfigError> {
    if load_env {
        // When --config is provided without explicit dotenv_path, check config parent as well as base_dir.
        if let Some(p) = dotenv_path {
            load_dotenv(Some(p), base_dir);
        } else if let Some(cfg_p) = config_path {
            let parent = cfg_p.parent().unwrap_or(base_dir);
            if parent.join(".env").is_file() {
                load_dotenv(Some(&parent.join(".env")), base_dir);
            } else {
                load_dotenv(None, base_dir);
            }
        } else {
            load_dotenv(None, base_dir);
        }
    }

    let (path, root) = if let Some(custom) = config_path {
        if !custom.exists() {
            return Err(ConfigError(format!(
                "Specified configuration file does not exist: {}",
                custom.display()
            )));
        }
        let abs = fs::canonicalize(custom).unwrap_or_else(|_| custom.to_path_buf());
        let parent = abs.parent().unwrap_or(base_dir).to_path_buf();
        (abs, parent)
    } else {
        let candidate = base_dir.join("config.toml");
        if !candidate.exists() {
            let example_path = base_dir.join("config.example.toml");
            return Err(ConfigError(format!(
                "Configuration file not found.\n\
                 Expected config.toml at: {}\n\n\
                 To fix this:\n\
                 1. Copy '{}' to 'config.toml'\n\
                 2. Or create a '.env' file with TELEGRAM_API_ID and TELEGRAM_API_HASH",
                candidate.display(),
                example_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("config.example.toml")
            )));
        }
        (candidate, base_dir.to_path_buf())
    };

    let content = fs::read_to_string(&path).map_err(|e| {
        ConfigError(format!(
            "Failed to read configuration file '{}': {e}",
            path.display()
        ))
    })?;

    let raw: RawConfig = toml::from_str(&content).map_err(|e| {
        ConfigError(format!(
            "Failed to parse configuration file '{}': {e}",
            path.display()
        ))
    })?;

    // Check environment variables first, then fallback to config.toml
    let env_api_id = env::var("TELEGRAM_API_ID")
        .ok()
        .or_else(|| env::var("TG_API_ID").ok());
    let env_api_hash = env::var("TELEGRAM_API_HASH")
        .ok()
        .or_else(|| env::var("TG_API_HASH").ok());

    let api_id: i32 = match env_api_id {
        Some(v) => v.trim().parse::<i32>().unwrap_or(0),
        None => match raw.telegram.api_id {
            Some(toml::Value::Integer(n)) => i32::try_from(n).unwrap_or(0),
            Some(toml::Value::String(s)) => s.trim().parse::<i32>().unwrap_or(0),
            _ => 0,
        },
    };

    let api_hash = env_api_hash
        .or(raw.telegram.api_hash)
        .unwrap_or_default()
        .trim()
        .to_string();

    let channel = raw
        .telegram
        .channel
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "business_standard_newspapers_pdf".to_string());

    let session_raw = raw
        .telegram
        .session_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "session/bs_downloader".to_string());
    let mut session_path = PathBuf::from(&session_raw);
    if !session_path.is_absolute() {
        session_path = root.join(session_path);
    }
    if let Some(parent) = session_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let target_raw = raw
        .download
        .target_folder
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "downloads".to_string());
    let mut target_folder = PathBuf::from(&target_raw);
    if !target_folder.is_absolute() {
        target_folder = root.join(target_folder);
    }
    let _ = fs::create_dir_all(&target_folder);

    let edition_keyword = non_empty_or(raw.download.edition_keyword, "mumbai");
    let publisher_keyword = raw
        .download
        .publisher_keyword
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "bs".to_string());
    let scan_message_limit = raw.download.scan_message_limit.unwrap_or(100);
    let filename_pattern = non_empty_or(raw.download.filename_pattern, "BS_Mumbai_{date}.pdf");
    let auto_open = raw.download.auto_open.unwrap_or(false);

    let papers = match raw.download.papers {
        Some(list) if !list.is_empty() => list,
        _ => vec!["bs".to_string(), "ie".to_string()],
    };

    let ie_filename_pattern =
        non_empty_or(raw.download.ie_filename_pattern, "IE_Mumbai_{date}.pdf");
    let mint_channel = non_empty_or(raw.download.mint_channel, "live_mint_newspaper");
    let mint_edition_keyword = non_empty_or(raw.download.mint_edition_keyword, &edition_keyword);
    let mint_filename_pattern =
        non_empty_or(raw.download.mint_filename_pattern, "Mint_Mumbai_{date}.pdf");

    let hindu_channel = non_empty_or(raw.download.hindu_channel, "-1004418408088");
    let hindu_edition_keyword = non_empty_or(raw.download.hindu_edition_keyword, "delhi");
    let hindu_filename_pattern =
        non_empty_or(raw.download.hindu_filename_pattern, "TH_Delhi_{date}.pdf");
    let hindu_scan_message_limit = raw.download.hindu_scan_message_limit.unwrap_or(200);

    let et_channel = non_empty_or(raw.download.et_channel, "thehindu_newspapers_pdf");
    let et_edition_keyword = non_empty_or(raw.download.et_edition_keyword, &edition_keyword);
    let et_filename_pattern =
        non_empty_or(raw.download.et_filename_pattern, "ET_Mumbai_{date}.pdf");
    let et_scan_message_limit = raw.download.et_scan_message_limit.unwrap_or(100);

    let fe_channel = non_empty_or(raw.download.fe_channel, "thehindu_newspapers_pdf");
    let fe_edition_keyword = non_empty_or(raw.download.fe_edition_keyword, &edition_keyword);
    let fe_filename_pattern =
        non_empty_or(raw.download.fe_filename_pattern, "FE_Mumbai_{date}.pdf");
    let fe_scan_message_limit = raw.download.fe_scan_message_limit.unwrap_or(100);

    let fallback_enabled = raw.download.fallback_enabled.unwrap_or(true);
    let connections_raw = raw.download.connections.unwrap_or(DEFAULT_CONNECTIONS);
    let connections = connections_raw.clamp(1, MAX_CONNECTIONS);
    if connections != connections_raw {
        log::warn!(
            "download.connections={connections_raw} out of range (1..={MAX_CONNECTIONS}); clamped to {connections}"
        );
    }

    let cfg = AppConfig {
        telegram: TelegramConfig {
            api_id,
            api_hash,
            channel,
            session_path,
        },
        download: DownloadConfig {
            target_folder,
            edition_keyword,
            publisher_keyword,
            scan_message_limit,
            filename_pattern,
            auto_open,
            papers,
            ie_filename_pattern,
            mint_channel,
            mint_edition_keyword,
            mint_filename_pattern,
            hindu_channel,
            hindu_edition_keyword,
            hindu_filename_pattern,
            hindu_scan_message_limit,
            et_channel,
            et_edition_keyword,
            et_filename_pattern,
            et_scan_message_limit,
            fe_channel,
            fe_edition_keyword,
            fe_filename_pattern,
            fe_scan_message_limit,
            fallback_enabled,
            connections,
        },
        project_root: root,
        config_file_path: path,
    };

    if validate_auth {
        validate_credentials(&cfg)?;
    }

    Ok(cfg)
}

fn non_empty_or(opt: Option<String>, fallback: &str) -> String {
    opt.map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}
