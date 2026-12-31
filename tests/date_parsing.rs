use bs_mumbai_downloader_rs::telegram::{extract_date, normalize_dmy, normalize_ymd};
use chrono::{TimeZone, Utc};

#[test]
fn test_normalize_dmy() {
    let cases = [
        ("24", "08", "2026", Some("24-08-2026")),
        ("24", "8", "2026", Some("24-08-2026")),
        ("4", "8", "2026", Some("04-08-2026")),
        ("24", "08", "26", Some("24-08-2026")),
        ("1", "1", "26", Some("01-01-2026")),
        ("29", "02", "2024", Some("29-02-2024")), // Leap year valid
        ("29", "02", "2023", None),               // Non-leap year invalid
        ("32", "01", "2026", None),               // Invalid day
        ("15", "13", "2026", None),               // Invalid month
    ];
    for (d, m, y, expected) in cases {
        assert_eq!(
            normalize_dmy(d, m, y).as_deref(),
            expected,
            "normalize_dmy({d}, {m}, {y})"
        );
    }
}

#[test]
fn test_normalize_ymd() {
    let cases = [
        ("2026", "08", "24", Some("24-08-2026")),
        ("2026", "8", "4", Some("04-08-2026")),
        ("2026", "13", "01", None),
    ];
    for (y, m, d, expected) in cases {
        assert_eq!(
            normalize_ymd(y, m, d).as_deref(),
            expected,
            "normalize_ymd({y}, {m}, {d})"
        );
    }
}

#[test]
fn test_extract_date() {
    let cases = [
        ("BS Mumbai 24.08.2026.pdf", "", Some("24-08-2026")),
        ("BS Mumbai 24.08.26.pdf", "", Some("24-08-2026")),
        ("BS_Mumbai_24-08-2026_ext.pdf", "", Some("24-08-2026")),
        ("BS-Mumbai-24-08-2026.pdf", "", Some("24-08-2026")),
        ("BS_Mumbai_24_08_2026.pdf", "", Some("24-08-2026")),
        (
            "document.pdf",
            "Business Standard Mumbai Edition 24.08.2026",
            Some("24-08-2026"),
        ),
        (
            "document.pdf",
            "BS Mumbai 24-08-2026 daily paper",
            Some("24-08-2026"),
        ),
        ("BS_Mumbai_4.8.2026.pdf", "", Some("04-08-2026")),
        ("BS_Mumbai_2026-08-24.pdf", "", Some("24-08-2026")),
        (
            "The Indian Express_Pune_20261120.pdf",
            "",
            Some("20-11-2026"),
        ),
        ("Mint_LiveMint MUMBAI_20261210.pdf", "", Some("10-12-2026")),
        (
            "THE HINDU HD Delhi Editable Full Edition 11~12~2026.pdf",
            "The Hindu",
            Some("11-12-2026"),
        ),
    ];
    for (filename, caption, expected) in cases {
        assert_eq!(
            extract_date(filename, caption, None).as_deref(),
            expected,
            "extract_date({filename:?}, {caption:?})"
        );
    }
}

#[test]
fn test_extract_date_fallback() {
    let fallback = Utc.with_ymd_and_hms(2026, 8, 24, 6, 30, 0).unwrap();
    assert_eq!(
        extract_date("", "", Some(fallback)).as_deref(),
        Some("24-08-2026")
    );
    assert_eq!(
        extract_date("generic_name.pdf", "no date here", Some(fallback)).as_deref(),
        Some("24-08-2026")
    );
}
