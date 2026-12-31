use bs_mumbai_downloader_rs::telegram::{
    CandidateMessage, PaperSpec, find_edition_in_messages, find_editions_in_messages,
    parse_numeric_channel_id,
};
use chrono::{TimeZone, Utc};

fn msg(id: i32, filename: &str, caption: &str) -> CandidateMessage {
    CandidateMessage {
        id,
        filename: filename.to_string(),
        caption: caption.to_string(),
        has_document: true,
        date: Some(Utc.with_ymd_and_hms(2026, 8, 24, 6, 0, 0).unwrap()),
        file_size: 1024 * 1024,
    }
}

#[test]
fn test_find_edition_finds_latest() {
    let messages = vec![
        msg(1, "Other_Paper_Delhi_24-08-2026.pdf", ""),
        msg(2, "BS_Delhi_24-08-2026.pdf", ""),
        msg(3, "BS_Mumbai_24-08-2026_ext.pdf", ""),
        msg(4, "BS_Mumbai_23-08-2026.pdf", ""),
    ];
    let matched = find_edition_in_messages(messages, "mumbai", "bs", None).unwrap();
    assert_eq!(matched.normalized_date, "24-08-2026");
    assert_eq!(matched.filename, "BS_Mumbai_24-08-2026_ext.pdf");
    assert!(matched.has_publisher_keyword);
}

#[test]
fn test_find_edition_target_date() {
    let messages = vec![
        msg(1, "BS_Mumbai_24-08-2026.pdf", ""),
        msg(2, "BS_Mumbai_23-08-2026.pdf", ""),
        msg(3, "BS_Mumbai_22-08-2026.pdf", ""),
    ];
    let matched = find_edition_in_messages(messages, "mumbai", "bs", Some("22-08-2026")).unwrap();
    assert_eq!(matched.normalized_date, "22-08-2026");
    assert_eq!(matched.message_id, 3);
}

#[test]
fn test_find_edition_in_caption() {
    let messages = vec![msg(
        1,
        "document.pdf",
        "Business Standard Mumbai 24.08.2026 edition",
    )];
    let matched = find_edition_in_messages(messages, "mumbai", "bs", None).unwrap();
    assert_eq!(matched.normalized_date, "24-08-2026");
}

#[test]
fn test_find_edition_none_found() {
    let messages = vec![
        msg(1, "Economic_Times_24-08-2026.pdf", ""),
        CandidateMessage {
            id: 2,
            filename: String::new(),
            caption: "Text message".to_string(),
            has_document: false,
            date: None,
            file_size: 0,
        },
    ];
    assert!(find_edition_in_messages(messages, "mumbai", "", None).is_none());
}

#[test]
fn test_find_edition_skips_different_publisher() {
    let messages = vec![
        msg(1, "IE_Mumbai_24-08-2026.pdf", ""),
        msg(2, "BS_Mumbai_24-08-2026.pdf", ""),
    ];
    let matched = find_edition_in_messages(messages, "mumbai", "bs", None).unwrap();
    assert_eq!(matched.filename, "BS_Mumbai_24-08-2026.pdf");
    assert_eq!(matched.message_id, 2);
}

#[test]
fn test_find_edition_finds_indian_express() {
    let messages = vec![
        msg(1, "BS_Mumbai_24-08-2026.pdf", ""),
        msg(2, "IE_Mumbai_24-08-2026.pdf", ""),
    ];
    let matched = find_edition_in_messages(messages, "mumbai", "ie", None).unwrap();
    assert_eq!(matched.filename, "IE_Mumbai_24-08-2026.pdf");
    assert_eq!(matched.message_id, 2);
}

#[test]
fn test_find_editions_both_papers() {
    let messages = vec![
        msg(1, "IE_Mumbai_24-08-2026.pdf", ""),
        msg(2, "BS_Mumbai_24-08-2026.pdf", ""),
    ];
    let papers = vec![
        PaperSpec {
            paper_id: "bs".into(),
            name: "Business Standard".into(),
            publisher_pattern: "bs".into(),
            filename_pattern: "BS_{date}.pdf".into(),
            edition_keyword: "mumbai".into(),
            channel: None,
            scan_limit: None,
        },
        PaperSpec {
            paper_id: "ie".into(),
            name: "Indian Express".into(),
            publisher_pattern: "ie".into(),
            filename_pattern: "IE_{date}.pdf".into(),
            edition_keyword: "mumbai".into(),
            channel: None,
            scan_limit: None,
        },
    ];
    let results = find_editions_in_messages(messages, &papers, None);
    assert_eq!(results.len(), 2);
    assert_eq!(results["bs"].filename, "BS_Mumbai_24-08-2026.pdf");
    assert_eq!(results["ie"].filename, "IE_Mumbai_24-08-2026.pdf");
}

#[test]
fn test_find_edition_mint_and_hindu_formats() {
    let messages = vec![
        msg(1, "Mint_LiveMint MUMBAI_20261210.pdf", ""),
        msg(2, "MUMBAI_Mint_09-12-2026.pdf", ""),
        msg(
            3,
            "THE HINDU HD Delhi Editable Full Edition 11~12~2026.pdf",
            "The Hindu",
        ),
        msg(4, "TH Delhi 10-12-2026.pdf", "The Hindu"),
        msg(5, "Hindustan Times Delhi 11-12-2026.pdf", ""),
    ];
    let papers = vec![
        PaperSpec {
            paper_id: "mint".into(),
            name: "Live Mint".into(),
            publisher_pattern: "mint".into(),
            filename_pattern: "Mint_Mumbai_{date}.pdf".into(),
            edition_keyword: "mumbai".into(),
            channel: None,
            scan_limit: None,
        },
        PaperSpec {
            paper_id: "hindu".into(),
            name: "The Hindu".into(),
            publisher_pattern: "hindu".into(),
            filename_pattern: "TH_Delhi_{date}.pdf".into(),
            edition_keyword: "delhi".into(),
            channel: None,
            scan_limit: None,
        },
    ];
    let results = find_editions_in_messages(messages, &papers, None);
    assert_eq!(
        results["mint"].filename,
        "Mint_LiveMint MUMBAI_20261210.pdf"
    );
    assert_eq!(results["mint"].normalized_date, "10-12-2026");
    assert_eq!(
        results["hindu"].filename,
        "THE HINDU HD Delhi Editable Full Edition 11~12~2026.pdf"
    );
    assert_eq!(results["hindu"].normalized_date, "11-12-2026");
    assert_eq!(parse_numeric_channel_id("-1004418408088"), Some(4418408088));
}

#[test]
fn test_hindu_regex_excludes_false_positives() {
    let messages = vec![
        msg(1, "Hindustan_Times_Delhi_11-12-2026.pdf", ""),
        msg(2, "11th_Edition_Delhi_11-12-2026.pdf", ""),
        msg(3, "TH Delhi 10-12-2026.pdf", "The Hindu"),
    ];
    let matched = find_edition_in_messages(messages, "delhi", "hindu", None).unwrap();
    assert_eq!(matched.filename, "TH Delhi 10-12-2026.pdf");
    assert_eq!(matched.normalized_date, "10-12-2026");
}

#[test]
fn test_find_editions_et_and_fe_formats() {
    let mut fe_msg = msg(1, "FE MUMBAI 11--12.pdf", "");
    fe_msg.date = Some(Utc.with_ymd_and_hms(2026, 12, 11, 6, 0, 0).unwrap());
    let messages = vec![
        fe_msg,
        msg(
            2,
            "The Economic Times_ETMumbaiBS-MumbaiCity_20261210.pdf",
            "",
        ),
        msg(3, "Mumbai_ET_09-12-2026.pdf", ""),
    ];
    let papers = vec![
        PaperSpec {
            paper_id: "et".into(),
            name: "Economic Times".into(),
            publisher_pattern: "et".into(),
            filename_pattern: "ET_Mumbai_{date}.pdf".into(),
            edition_keyword: "mumbai".into(),
            channel: None,
            scan_limit: None,
        },
        PaperSpec {
            paper_id: "fe".into(),
            name: "Financial Express".into(),
            publisher_pattern: "fe".into(),
            filename_pattern: "FE_Mumbai_{date}.pdf".into(),
            edition_keyword: "mumbai".into(),
            channel: None,
            scan_limit: None,
        },
    ];
    let results = find_editions_in_messages(messages, &papers, None);
    assert_eq!(results["fe"].filename, "FE MUMBAI 11--12.pdf");
    assert_eq!(results["fe"].normalized_date, "11-12-2026");
    assert_eq!(
        results["et"].filename,
        "The Economic Times_ETMumbaiBS-MumbaiCity_20261210.pdf"
    );
    assert_eq!(results["et"].normalized_date, "10-12-2026");
}
