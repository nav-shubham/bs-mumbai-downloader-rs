use std::path::PathBuf;

use clap::{Parser, ValueEnum};

use crate::telegram::extract_date;

/// Supported `-p / --paper` CLI values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PaperArg {
    Bs,
    Ie,
    Mint,
    Hindu,
    Et,
    Fe,
    All,
    Both,
}

impl PaperArg {
    pub fn as_str(self) -> &'static str {
        match self {
            PaperArg::Bs => "bs",
            PaperArg::Ie => "ie",
            PaperArg::Mint => "mint",
            PaperArg::Hindu => "hindu",
            PaperArg::Et => "et",
            PaperArg::Fe => "fe",
            PaperArg::All => "all",
            PaperArg::Both => "both",
        }
    }
}

/// Download Business Standard, Indian Express, Live Mint, The Hindu, Economic Times,
/// and Financial Express PDFs from Telegram (with dailyepaper.in fallback).
#[derive(Debug, Clone, Parser)]
#[command(
    name = "bsmumbai",
    version,
    about = "Download Business Standard, Indian Express, Live Mint, The Hindu, Economic Times, and Financial Express PDFs from Telegram."
)]
pub struct CliArgs {
    /// Choose newspaper: 'bs', 'ie', 'mint', 'hindu', 'et', 'fe', 'both' (bs+ie), or 'all' (default: all configured).
    #[arg(short = 'p', long = "paper", value_enum)]
    pub paper: Option<PaperArg>,

    /// Target edition date in DD-MM-YYYY format (e.g. 24-08-2026) for backfilling.
    #[arg(long = "date")]
    pub date: Option<String>,

    /// Open the PDF in the default PDF viewer after downloading or if already downloaded.
    #[arg(short = 'o', long = "open")]
    pub open: bool,

    /// Open the most recently downloaded PDF edition locally without connecting to Telegram.
    #[arg(long = "open-latest")]
    pub open_latest: bool,

    /// Re-download the edition even if the file already exists locally.
    #[arg(long = "force")]
    pub force: bool,

    /// Override the number of recent messages to scan (default from config.toml).
    #[arg(long = "limit")]
    pub limit: Option<usize>,

    /// Path to custom config.toml configuration file.
    #[arg(long = "config")]
    pub config: Option<PathBuf>,

    /// List all existing downloaded PDF editions and exit.
    #[arg(long = "list")]
    pub list: bool,

    /// Disable fallback to dailyepaper.in if Telegram fails.
    #[arg(long = "no-fallback")]
    pub no_fallback: bool,

    /// Enable debug-level logging and detailed error diagnostics.
    #[arg(short = 'v', long = "verbose")]
    pub verbose: bool,
}

/// Normalize user-supplied date string into DD-MM-YYYY format.
pub fn normalize_input_date(date_str: &str) -> Option<String> {
    extract_date(date_str, "", None)
}
