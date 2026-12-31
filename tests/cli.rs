use bs_mumbai_downloader_rs::cli::{CliArgs, PaperArg, normalize_input_date};
use clap::Parser;

#[test]
fn test_build_parser_defaults() {
    let args = CliArgs::try_parse_from(["bsmumbai"]).unwrap();
    assert_eq!(args.paper, None);
    assert_eq!(args.date, None);
    assert!(!args.force);
    assert_eq!(args.limit, None);
    assert_eq!(args.config, None);
    assert!(!args.list);
    assert!(!args.open);
    assert!(!args.open_latest);
    assert!(!args.verbose);
    assert!(!args.no_fallback);
}

#[test]
fn test_build_parser_options() {
    let args = CliArgs::try_parse_from([
        "bsmumbai",
        "-p",
        "ie",
        "--date",
        "24-08-2026",
        "-o",
        "--force",
        "--limit",
        "150",
        "--config",
        "custom_config.toml",
        "--verbose",
    ])
    .unwrap();
    assert_eq!(args.paper, Some(PaperArg::Ie));
    assert_eq!(args.date.as_deref(), Some("24-08-2026"));
    assert!(args.open);
    assert!(args.force);
    assert_eq!(args.limit, Some(150));
    assert_eq!(
        args.config.as_deref().and_then(|p| p.to_str()),
        Some("custom_config.toml")
    );
    assert!(args.verbose);
}

#[test]
fn test_build_parser_open_latest() {
    let args = CliArgs::try_parse_from(["bsmumbai", "--open-latest"]).unwrap();
    assert!(args.open_latest);
}

#[test]
fn test_build_parser_mint_and_hindu() {
    assert_eq!(
        CliArgs::try_parse_from(["bsmumbai", "-p", "mint"])
            .unwrap()
            .paper,
        Some(PaperArg::Mint)
    );
    assert_eq!(
        CliArgs::try_parse_from(["bsmumbai", "-p", "hindu"])
            .unwrap()
            .paper,
        Some(PaperArg::Hindu)
    );
    assert_eq!(
        CliArgs::try_parse_from(["bsmumbai", "-p", "et"])
            .unwrap()
            .paper,
        Some(PaperArg::Et)
    );
    assert_eq!(
        CliArgs::try_parse_from(["bsmumbai", "-p", "fe"])
            .unwrap()
            .paper,
        Some(PaperArg::Fe)
    );
    assert_eq!(
        CliArgs::try_parse_from(["bsmumbai", "-p", "all"])
            .unwrap()
            .paper,
        Some(PaperArg::All)
    );
    assert_eq!(
        CliArgs::try_parse_from(["bsmumbai", "-p", "both"])
            .unwrap()
            .paper,
        Some(PaperArg::Both)
    );
    assert!(
        CliArgs::try_parse_from(["bsmumbai", "--no-fallback"])
            .unwrap()
            .no_fallback
    );
}

#[test]
fn test_normalize_input_date() {
    assert_eq!(
        normalize_input_date("24-08-2026").as_deref(),
        Some("24-08-2026")
    );
    assert_eq!(
        normalize_input_date("24.08.2026").as_deref(),
        Some("24-08-2026")
    );
    assert_eq!(
        normalize_input_date("24/08/2026").as_deref(),
        Some("24-08-2026")
    );
    assert_eq!(
        normalize_input_date("4.8.2026").as_deref(),
        Some("04-08-2026")
    );
    assert_eq!(normalize_input_date("invalid-date"), None);
}
