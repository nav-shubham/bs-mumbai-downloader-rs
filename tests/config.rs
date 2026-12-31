use std::env;
use std::fs;
use std::path::Path;
use std::sync::Mutex;

use bs_mumbai_downloader_rs::config::{
    DEFAULT_CONNECTIONS, load_config_with_base, resolve_base_dir_from_exe, validate_credentials,
};
use tempfile::tempdir;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn clear_tg_env() {
    unsafe {
        for key in [
            "TELEGRAM_API_ID",
            "TELEGRAM_API_HASH",
            "TG_API_ID",
            "TG_API_HASH",
        ] {
            env::remove_var(key);
        }
    }
}

fn with_clean_env<F: FnOnce()>(f: F) {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear_tg_env();
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    clear_tg_env();
    if let Err(e) = res {
        std::panic::resume_unwind(e);
    }
}

#[test]
fn test_load_config_missing_file() {
    with_clean_env(|| {
        let tmp = tempdir().unwrap();
        let missing = tmp.path().join("non_existent.toml");
        let err =
            load_config_with_base(tmp.path(), Some(&missing), false, None, false).unwrap_err();
        assert!(
            err.to_string()
                .contains("Specified configuration file does not exist"),
            "unexpected error: {err}"
        );
    });
}

#[test]
fn test_load_config_unconfigured_credentials() {
    with_clean_env(|| {
        let tmp = tempdir().unwrap();
        let cfg_file = tmp.path().join("config.toml");
        fs::write(
            &cfg_file,
            r#"
[telegram]
api_id = 0
api_hash = ""
channel = "business_standard_newspapers_pdf"

[download]
target_folder = "downloads"
"#,
        )
        .unwrap();

        let err =
            load_config_with_base(tmp.path(), Some(&cfg_file), true, None, false).unwrap_err();
        assert!(
            err.to_string()
                .contains("Telegram API credentials are not configured")
        );

        let cfg = load_config_with_base(tmp.path(), Some(&cfg_file), false, None, false).unwrap();
        assert_eq!(cfg.telegram.api_id, 0);
        let err2 = validate_credentials(&cfg).unwrap_err();
        assert!(
            err2.to_string()
                .contains("Telegram API credentials are not configured")
        );
    });
}

#[test]
fn test_load_config_from_env_vars() {
    with_clean_env(|| {
        unsafe {
            env::set_var("TELEGRAM_API_ID", "99887766");
            env::set_var("TELEGRAM_API_HASH", "hash_from_env_var");
        }
        let tmp = tempdir().unwrap();
        let cfg_file = tmp.path().join("config.toml");
        fs::write(
            &cfg_file,
            r#"
[telegram]
api_id = 0
api_hash = ""

[download]
target_folder = "downloads"
"#,
        )
        .unwrap();

        let cfg = load_config_with_base(tmp.path(), Some(&cfg_file), true, None, false).unwrap();
        assert_eq!(cfg.telegram.api_id, 99887766);
        assert_eq!(cfg.telegram.api_hash, "hash_from_env_var");
    });
}

#[test]
fn test_load_config_from_dotenv_file() {
    with_clean_env(|| {
        let tmp = tempdir().unwrap();
        let dotenv_file = tmp.path().join(".env");
        fs::write(
            &dotenv_file,
            "TELEGRAM_API_ID=55443322\nTELEGRAM_API_HASH=\"hash_from_dotenv\"\n",
        )
        .unwrap();
        let cfg_file = tmp.path().join("config.toml");
        fs::write(
            &cfg_file,
            r#"
[telegram]
api_id = 0
api_hash = ""

[download]
target_folder = "downloads"
"#,
        )
        .unwrap();

        let cfg =
            load_config_with_base(tmp.path(), Some(&cfg_file), true, Some(&dotenv_file), true)
                .unwrap();
        assert_eq!(cfg.telegram.api_id, 55443322);
        assert_eq!(cfg.telegram.api_hash, "hash_from_dotenv");
    });
}

#[test]
fn test_load_config_valid() {
    with_clean_env(|| {
        let tmp = tempdir().unwrap();
        let session_dir = tmp.path().join("session");
        let target_dir = tmp.path().join("my_downloads");
        let cfg_file = tmp.path().join("config.toml");
        let session_str = session_dir.to_string_lossy().replace('\\', "/");
        let target_str = target_dir.to_string_lossy().replace('\\', "/");
        fs::write(
            &cfg_file,
            format!(
                r#"
[telegram]
api_id = 12345678
api_hash = "abcdef0123456789abcdef0123456789"
channel = "test_channel"
session_path = "{session_str}/custom_session"

[download]
target_folder = "{target_str}"
edition_keyword = "mumbai"
publisher_keyword = "bs"
scan_message_limit = 50
filename_pattern = "BS_{{date}}.pdf"
"#
            ),
        )
        .unwrap();

        let cfg = load_config_with_base(tmp.path(), Some(&cfg_file), false, None, false).unwrap();
        assert_eq!(cfg.telegram.api_id, 12345678);
        assert_eq!(cfg.telegram.api_hash, "abcdef0123456789abcdef0123456789");
        assert_eq!(cfg.telegram.channel, "test_channel");
        assert_eq!(
            cfg.telegram
                .session_path
                .file_name()
                .and_then(|s| s.to_str()),
            Some("custom_session")
        );
        assert_eq!(
            cfg.download
                .target_folder
                .file_name()
                .and_then(|s| s.to_str()),
            Some("my_downloads")
        );
        assert_eq!(cfg.download.edition_keyword, "mumbai");
        assert_eq!(cfg.download.publisher_keyword, "bs");
        assert_eq!(cfg.download.scan_message_limit, 50);
        assert_eq!(cfg.download.filename_pattern, "BS_{date}.pdf");
        assert_eq!(cfg.download.papers, vec!["bs", "ie"]);
        assert_eq!(cfg.download.ie_filename_pattern, "IE_Mumbai_{date}.pdf");
        assert_eq!(cfg.download.mint_channel, "live_mint_newspaper");
        assert_eq!(cfg.download.mint_filename_pattern, "Mint_Mumbai_{date}.pdf");
        assert_eq!(cfg.download.hindu_channel, "-1004418408088");
        assert_eq!(cfg.download.hindu_edition_keyword, "delhi");
        assert_eq!(cfg.download.hindu_filename_pattern, "TH_Delhi_{date}.pdf");
        assert_eq!(cfg.download.hindu_scan_message_limit, 200);
        assert_eq!(cfg.download.et_channel, "thehindu_newspapers_pdf");
        assert_eq!(cfg.download.et_filename_pattern, "ET_Mumbai_{date}.pdf");
        assert_eq!(cfg.download.et_scan_message_limit, 100);
        assert_eq!(cfg.download.fe_channel, "thehindu_newspapers_pdf");
        assert_eq!(cfg.download.fe_filename_pattern, "FE_Mumbai_{date}.pdf");
        assert_eq!(cfg.download.fe_scan_message_limit, 100);
        assert_eq!(cfg.download.connections, DEFAULT_CONNECTIONS);
    });
}

#[test]
fn test_load_config_custom_papers() {
    with_clean_env(|| {
        let tmp = tempdir().unwrap();
        let cfg_file = tmp.path().join("config.toml");
        fs::write(
            &cfg_file,
            r#"
[telegram]
api_id = 11111111
api_hash = "abcdef0123456789"
channel = "test_channel"

[download]
papers = ["bs", "mint", "hindu", "et", "fe"]
ie_filename_pattern = "Custom_IE_{date}.pdf"
mint_channel = "thehindu_newspapers_pdf"
hindu_channel = "-100123456"
hindu_edition_keyword = "mumbai"
hindu_filename_pattern = "Hindu_{date}.pdf"
hindu_scan_message_limit = 300
et_channel = "custom_et"
et_filename_pattern = "Custom_ET_{date}.pdf"
fe_channel = "custom_fe"
fe_filename_pattern = "Custom_FE_{date}.pdf"
connections = 12
"#,
        )
        .unwrap();

        let cfg = load_config_with_base(tmp.path(), Some(&cfg_file), false, None, false).unwrap();
        assert_eq!(cfg.download.papers, vec!["bs", "mint", "hindu", "et", "fe"]);
        assert_eq!(cfg.download.ie_filename_pattern, "Custom_IE_{date}.pdf");
        assert_eq!(cfg.download.mint_channel, "thehindu_newspapers_pdf");
        assert_eq!(cfg.download.hindu_channel, "-100123456");
        assert_eq!(cfg.download.hindu_edition_keyword, "mumbai");
        assert_eq!(cfg.download.hindu_filename_pattern, "Hindu_{date}.pdf");
        assert_eq!(cfg.download.hindu_scan_message_limit, 300);
        assert_eq!(cfg.download.et_channel, "custom_et");
        assert_eq!(cfg.download.et_filename_pattern, "Custom_ET_{date}.pdf");
        assert_eq!(cfg.download.fe_channel, "custom_fe");
        assert_eq!(cfg.download.fe_filename_pattern, "Custom_FE_{date}.pdf");
        assert_eq!(cfg.download.connections, 12);
    });
}

#[test]
fn test_resolve_base_dir_from_exe_dist_layout() {
    let tmp = tempdir().unwrap();
    let dist_linux = tmp.path().join("dist").join("linux");
    fs::create_dir_all(&dist_linux).unwrap();
    fs::write(tmp.path().join("config.toml"), "").unwrap();

    let exe = dist_linux.join("bsmumbai");
    assert_eq!(resolve_base_dir_from_exe(&exe), tmp.path());

    // If config.toml lives right beside the exe, prefer exe_dir
    fs::write(dist_linux.join("config.toml"), "").unwrap();
    assert_eq!(resolve_base_dir_from_exe(&exe), dist_linux.as_path());
    assert_ne!(
        resolve_base_dir_from_exe(Path::new("/nonexistent/bsmumbai")),
        Path::new("")
    );
}
