use bs_mumbai_downloader_rs::fallback::{
    match_fallback_paper, parse_editions_html, parse_fallback_date, parse_index_html,
};

#[test]
fn test_parse_fallback_date() {
    assert_eq!(
        parse_fallback_date("11 Dec 2026").as_deref(),
        Some("11-12-2026")
    );
    assert_eq!(
        parse_fallback_date("9 January 2026").as_deref(),
        Some("09-01-2026")
    );
    assert_eq!(parse_fallback_date("invalid"), None);
}

#[test]
fn test_match_fallback_paper_avoids_hindu_analysis() {
    let papers = vec![
        (
            "Hindu Analysis".to_string(),
            "https://example.com/hindu-analysis".to_string(),
        ),
        (
            "The Hindu".to_string(),
            "https://example.com/the-hindu".to_string(),
        ),
        (
            "Live Mint".to_string(),
            "https://example.com/live-mint".to_string(),
        ),
    ];
    assert_eq!(
        match_fallback_paper("hindu", &papers),
        Some(("The Hindu", "https://example.com/the-hindu"))
    );
    assert_eq!(
        match_fallback_paper("mint", &papers),
        Some(("Live Mint", "https://example.com/live-mint"))
    );
    assert_eq!(match_fallback_paper("ie", &papers), None);
}

#[test]
fn test_parse_index_html_card_layout() {
    let html = r#"
    <html><body>
      <div class="dep-news-card">
        <div class="badge">TH</div>
        <div class="title">The Hindu</div>
        <a href="https://dailyepaper.in/the-hindu/">Download</a>
      </div>
      <div class="dep-news-card">
        <div class="badge">BS</div>
        <div class="title">Business&nbsp;Standard</div>
        <a href="https://dailyepaper.in/business-standard/">Download</a>
      </div>
    </body></html>
    "#;
    let parsed = parse_index_html(html);
    assert_eq!(
        parsed,
        vec![
            (
                "The Hindu".to_string(),
                "https://dailyepaper.in/the-hindu/".to_string()
            ),
            (
                "Business Standard".to_string(),
                "https://dailyepaper.in/business-standard/".to_string()
            ),
        ]
    );
}

#[test]
fn test_parse_editions_html() {
    let html = r#"
    <html><body>
      <p>11 Dec 2026 <a href="https://drive.google.com/file/d/abc123_XYZ/view">Download</a></p>
      <p>10 Dec 2026 <a href="https://drive.google.com/open?id=def456">Download</a></p>
    </body></html>
    "#;
    let parsed = parse_editions_html(html);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].0, "11 Dec 2026");
    assert_eq!(parsed[0].2, "abc123_XYZ");
    assert_eq!(parsed[1].0, "10 Dec 2026");
    assert_eq!(parsed[1].2, "def456");
}
