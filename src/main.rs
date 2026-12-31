use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bs_mumbai_downloader_rs::VERSION;
use bs_mumbai_downloader_rs::cli::{CliArgs, normalize_input_date};
use bs_mumbai_downloader_rs::config::{
    ALL_PAPER_IDS, AppConfig, load_config, normalize_paper_id, validate_credentials,
};
use bs_mumbai_downloader_rs::downloader::download_edition;
use bs_mumbai_downloader_rs::fallback::download_via_dailyepaper;
use bs_mumbai_downloader_rs::state::{
    get_target_filepath, identify_paper, is_already_downloaded, list_downloaded_files,
    open_file_in_viewer,
};
use bs_mumbai_downloader_rs::telegram::{
    EditionMatch, PaperSpec, connect_and_authorize, find_editions,
};
use chrono::{DateTime, Local};
use clap::Parser;
use comfy_table::presets::UTF8_FULL;
use comfy_table::{Cell, CellAlignment, ContentArrangement, Table};

fn setup_logging(verbose: bool) {
    let default_filter = if verbose { "debug" } else { "info" };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(default_filter))
        .format_timestamp(None)
        .format_module_path(verbose)
        .format_target(verbose)
        .init();
}

fn print_banner() {
    println!("Newspaper Telegram Downloader v{VERSION}");
    println!(
        "Fetches Business Standard, Indian Express, Live Mint, The Hindu, Economic Times & Financial Express PDFs"
    );
}

fn show_downloaded_files(target_folder: &Path, paper_id: Option<&str>) {
    let files = list_downloaded_files(target_folder, paper_id);
    if files.is_empty() {
        println!(
            "No downloaded editions found in: {}",
            target_folder.display()
        );
        return;
    }

    let mut table = Table::new();
    table
        .load_style(UTF8_FULL.with_rounded_corners())
        .set_content_arrangement(ContentArrangement::Disabled)
        .set_header(vec![
            "Filename",
            "Publication",
            "Size (MB)",
            "Last Modified",
        ]);

    for f in &files {
        let meta = match fs::metadata(f) {
            Ok(m) => m,
            Err(_) => continue,
        };
        let size_mb = meta.len() as f64 / (1024.0 * 1024.0);
        let mtime_str = meta
            .modified()
            .ok()
            .map(|t| {
                let dt: DateTime<Local> = t.into();
                dt.format("%d-%m-%Y %H:%M:%S").to_string()
            })
            .unwrap_or_else(|| "-".to_string());
        let name = f
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let pub_name = identify_paper(&name);

        table.add_row(vec![
            Cell::new(name),
            Cell::new(pub_name),
            Cell::new(format!("{size_mb:.2} MB")).set_alignment(CellAlignment::Right),
            Cell::new(mtime_str).set_alignment(CellAlignment::Right),
        ]);
    }

    println!("Downloaded Editions ({})", target_folder.display());
    println!("{table}");
}

fn resolve_paper_specs(paper_arg: Option<&str>, config: &AppConfig) -> Vec<PaperSpec> {
    let arg_clean = paper_arg.unwrap_or("").trim().to_lowercase();
    let raw_ids: Vec<String> = match arg_clean.as_str() {
        "all" => ALL_PAPER_IDS.iter().map(|s| (*s).to_string()).collect(),
        "both" => vec!["bs".to_string(), "ie".to_string()],
        "" => config
            .download
            .papers
            .iter()
            .map(|p| normalize_paper_id(p))
            .collect(),
        other => vec![normalize_paper_id(other)],
    };

    let mut ordered = Vec::new();
    for id in raw_ids {
        if !ordered.contains(&id) {
            ordered.push(id);
        }
    }

    ordered
        .into_iter()
        .filter_map(|pid| match pid.as_str() {
            "bs" => Some(PaperSpec {
                paper_id: "bs".into(),
                name: "Business Standard".into(),
                publisher_pattern: "bs".into(),
                filename_pattern: config.download.filename_pattern.clone(),
                edition_keyword: config.download.edition_keyword.clone(),
                channel: Some(config.telegram.channel.clone()),
                scan_limit: None,
            }),
            "ie" => Some(PaperSpec {
                paper_id: "ie".into(),
                name: "Indian Express".into(),
                publisher_pattern: "ie".into(),
                filename_pattern: config.download.ie_filename_pattern.clone(),
                edition_keyword: config.download.edition_keyword.clone(),
                channel: Some(config.telegram.channel.clone()),
                scan_limit: None,
            }),
            "mint" => Some(PaperSpec {
                paper_id: "mint".into(),
                name: "Live Mint".into(),
                publisher_pattern: "mint".into(),
                filename_pattern: config.download.mint_filename_pattern.clone(),
                edition_keyword: config.download.mint_edition_keyword.clone(),
                channel: Some(config.download.mint_channel.clone()),
                scan_limit: None,
            }),
            "hindu" => Some(PaperSpec {
                paper_id: "hindu".into(),
                name: "The Hindu".into(),
                publisher_pattern: "hindu".into(),
                filename_pattern: config.download.hindu_filename_pattern.clone(),
                edition_keyword: config.download.hindu_edition_keyword.clone(),
                channel: Some(config.download.hindu_channel.clone()),
                scan_limit: Some(config.download.hindu_scan_message_limit),
            }),
            "et" => Some(PaperSpec {
                paper_id: "et".into(),
                name: "Economic Times".into(),
                publisher_pattern: "et".into(),
                filename_pattern: config.download.et_filename_pattern.clone(),
                edition_keyword: config.download.et_edition_keyword.clone(),
                channel: Some(config.download.et_channel.clone()),
                scan_limit: Some(config.download.et_scan_message_limit),
            }),
            "fe" => Some(PaperSpec {
                paper_id: "fe".into(),
                name: "Financial Express".into(),
                publisher_pattern: "fe".into(),
                filename_pattern: config.download.fe_filename_pattern.clone(),
                edition_keyword: config.download.fe_edition_keyword.clone(),
                channel: Some(config.download.fe_channel.clone()),
                scan_limit: Some(config.download.fe_scan_message_limit),
            }),
            _ => None,
        })
        .collect()
}

fn format_channel_label(channel: &str) -> String {
    if channel
        .trim_start_matches('-')
        .chars()
        .all(|c| c.is_ascii_digit())
    {
        channel.to_string()
    } else {
        format!("@{channel}")
    }
}

fn print_download_summary(publication: &str, edition_date: &str, saved_file: &Path, source: &str) {
    let size_mb = fs::metadata(saved_file)
        .map(|m| m.len() as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0);
    let abs = fs::canonicalize(saved_file).unwrap_or_else(|_| saved_file.to_path_buf());
    println!("✓ Download Complete!");
    println!("  Publication:  {publication}");
    println!("  Edition Date: {edition_date}");
    println!("  Source:       {source}");
    println!("  File Size:    {size_mb:.2} MB");
    println!("  Saved Path:   {}", abs.display());
}

fn print_already_downloaded(name: &str, edition_date: &str, target_path: &Path) {
    let size_mb = fs::metadata(target_path)
        .map(|m| m.len() as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0);
    println!(
        "✓ Already downloaded: {name} edition for {edition_date} already exists at:\n  {} ({size_mb:.2} MB)\n(Use --force to re-download if needed)",
        target_path.display()
    );
}

async fn run_downloader(args: &CliArgs, config: &AppConfig) -> u8 {
    let should_open = args.open || config.download.auto_open;
    let fallback_enabled = config.download.fallback_enabled && !args.no_fallback;

    let target_date = if let Some(raw_date) = args.date.as_deref() {
        match normalize_input_date(raw_date) {
            Some(d) => {
                println!("Searching specifically for date: {d}");
                Some(d)
            }
            None => {
                eprintln!(
                    "Error: Invalid date format '{raw_date}'. Please use DD-MM-YYYY (e.g. 24-08-2026)."
                );
                return 1;
            }
        }
    } else {
        None
    };

    let scan_limit = args.limit.unwrap_or(config.download.scan_message_limit);
    let paper_arg = args.paper.map(|p| p.as_str());
    let paper_specs = resolve_paper_specs(paper_arg, config);
    if paper_specs.is_empty() {
        eprintln!("Error: No valid newspapers configured or selected.");
        return 1;
    }

    let mut files_to_open: Vec<PathBuf> = Vec::new();
    let mut remaining_specs: Vec<PaperSpec> = Vec::new();
    let mut any_success = false;

    let mut telegram_ready = true;
    if let Err(e) = validate_credentials(config) {
        if !fallback_enabled {
            eprintln!("Configuration Error\n\n{e}");
            return 1;
        }
        eprintln!("Telegram unavailable ({e}). Falling back to dailyepaper.in...");
        telegram_ready = false;
        remaining_specs = paper_specs.clone();
    }

    let tg_session = if telegram_ready {
        match connect_and_authorize(config).await {
            Ok(s) => Some(s),
            Err(e) => {
                if !fallback_enabled {
                    eprintln!("Connection Error: {e:#}");
                    return 1;
                }
                eprintln!("Connection Error: {e:#}\nFalling back to dailyepaper.in...");
                remaining_specs = paper_specs.clone();
                None
            }
        }
    } else {
        None
    };

    if let Some(tg) = tg_session {
        // Group papers by channel so each channel is scanned once per run.
        let mut channel_order: Vec<String> = Vec::new();
        let mut channel_groups: HashMap<String, Vec<PaperSpec>> = HashMap::new();
        for spec in &paper_specs {
            let ch = spec
                .channel
                .clone()
                .unwrap_or_else(|| config.telegram.channel.clone());
            if !channel_groups.contains_key(&ch) {
                channel_order.push(ch.clone());
            }
            channel_groups.entry(ch).or_default().push(spec.clone());
        }

        let mut matches: HashMap<String, EditionMatch> = HashMap::new();
        let mut effective_limits: HashMap<String, usize> = HashMap::new();

        for ch in &channel_order {
            let ch_papers = &channel_groups[ch];
            let ch_limit = match args.limit {
                Some(l) => l,
                None => ch_papers
                    .iter()
                    .filter_map(|p| p.scan_limit)
                    .fold(scan_limit, usize::max),
            };
            let ch_label = format_channel_label(ch);
            let names: Vec<&str> = ch_papers.iter().map(|p| p.name.as_str()).collect();
            println!(
                "Scanning {ch_label} (limit: {ch_limit}) for {}...",
                names.join(", ")
            );

            match find_editions(&tg.client, ch, ch_papers, ch_limit, target_date.as_deref()).await {
                Ok(ch_matches) => matches.extend(ch_matches),
                Err(e) => eprintln!("Failed to scan {ch_label}: {e:#}"),
            }

            for p in ch_papers {
                effective_limits.insert(p.paper_id.clone(), ch_limit);
            }
        }

        for spec in &paper_specs {
            let ch = spec.channel.as_deref().unwrap_or(&config.telegram.channel);
            let ch_label = format_channel_label(ch);
            let paper_limit = effective_limits
                .get(&spec.paper_id)
                .copied()
                .unwrap_or(scan_limit);

            let Some(m) = matches.get(&spec.paper_id) else {
                if let Some(ref td) = target_date {
                    println!(
                        "Not Found on Telegram: No {} ({}) edition found for date {td} in {ch_label} within the last {paper_limit} messages.",
                        spec.name, spec.edition_keyword
                    );
                } else {
                    println!(
                        "Not Found on Telegram: No recent {} ({}) edition found in {ch_label} within the last {paper_limit} messages.",
                        spec.name, spec.edition_keyword
                    );
                }
                remaining_specs.push(spec.clone());
                continue;
            };

            let target_path = get_target_filepath(
                &config.download.target_folder,
                &spec.filename_pattern,
                &m.normalized_date,
            );

            if is_already_downloaded(&target_path) && !args.force {
                print_already_downloaded(&spec.name, &m.normalized_date, &target_path);
                if should_open {
                    files_to_open.push(target_path);
                }
                any_success = true;
                continue;
            }

            println!(
                "Found Edition: {} - {} ({})",
                spec.name,
                m.normalized_date,
                if m.filename.is_empty() {
                    "Document"
                } else {
                    &m.filename
                }
            );

            match download_edition(&tg, m, &target_path, config.download.connections).await {
                Ok(saved) => {
                    print_download_summary(&spec.name, &m.normalized_date, &saved, "Telegram");
                    if should_open {
                        files_to_open.push(saved);
                    }
                    any_success = true;
                }
                Err(e) => {
                    eprintln!("Telegram download failed for {}: {e:#}", spec.name);
                    if e.to_string().contains("cancelled") {
                        tg.disconnect().await;
                        return 130;
                    }
                    remaining_specs.push(spec.clone());
                }
            }
        }

        tg.disconnect().await;
    }

    if !remaining_specs.is_empty() && fallback_enabled {
        println!(
            "\nFalling back to dailyepaper.in for {} paper(s)...",
            remaining_specs.len()
        );
        let fallback_results = download_via_dailyepaper(
            &remaining_specs,
            &config.download.target_folder,
            target_date.as_deref(),
            args.force,
        )
        .await;
        for res in fallback_results {
            if res.already_existed {
                print_already_downloaded(&res.paper_name, &res.normalized_date, &res.file_path);
            } else {
                print_download_summary(
                    &res.paper_name,
                    &res.normalized_date,
                    &res.file_path,
                    "dailyepaper.in",
                );
            }
            if should_open {
                files_to_open.push(res.file_path);
            }
            any_success = true;
        }
    }

    if should_open {
        for f in files_to_open {
            println!(
                "Opening {} in default viewer...",
                f.file_name().and_then(|s| s.to_str()).unwrap_or("")
            );
            open_file_in_viewer(&f);
        }
    }

    if any_success { 0 } else { 1 }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = CliArgs::parse();
    setup_logging(args.verbose);
    print_banner();

    let config = match load_config(args.config.as_deref(), false, None, true) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Configuration Error\n\n{e}");
            return ExitCode::from(1);
        }
    };

    if args.list {
        show_downloaded_files(
            &config.download.target_folder,
            args.paper.map(|p| p.as_str()),
        );
        return ExitCode::SUCCESS;
    }

    if args.open_latest {
        let files = list_downloaded_files(
            &config.download.target_folder,
            args.paper.map(|p| p.as_str()),
        );
        let Some(latest) = files.first() else {
            let desc = args
                .paper
                .map(|p| format!(" for '{}'", p.as_str()))
                .unwrap_or_default();
            println!(
                "No downloaded editions found{desc} in: {}",
                config.download.target_folder.display()
            );
            return ExitCode::from(1);
        };
        println!(
            "Opening latest downloaded edition: {}",
            latest.file_name().and_then(|s| s.to_str()).unwrap_or("")
        );
        open_file_in_viewer(latest);
        return ExitCode::SUCCESS;
    }

    let code = run_downloader(&args, &config).await;
    ExitCode::from(code)
}
