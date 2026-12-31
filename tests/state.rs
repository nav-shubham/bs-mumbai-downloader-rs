use std::fs;

use bs_mumbai_downloader_rs::state::{
    get_target_filepath, identify_paper, is_already_downloaded, list_downloaded_files,
    open_file_in_viewer,
};
use tempfile::tempdir;

#[test]
fn test_get_target_filepath() {
    let tmp = tempdir().unwrap();
    let target = get_target_filepath(tmp.path(), "BS_Mumbai_{date}.pdf", "24-08-2026");
    assert_eq!(target, tmp.path().join("BS_Mumbai_24-08-2026.pdf"));
}

#[test]
fn test_is_already_downloaded() {
    let tmp = tempdir().unwrap();
    let target = tmp.path().join("BS_Mumbai_24-08-2026.pdf");
    assert!(!is_already_downloaded(&target));

    fs::write(&target, b"").unwrap();
    assert!(!is_already_downloaded(&target));

    fs::write(&target, b"%PDF-1.4 test content").unwrap();
    assert!(is_already_downloaded(&target));
}

#[test]
fn test_list_downloaded_files() {
    let tmp = tempdir().unwrap();
    let f1 = tmp.path().join("BS_Mumbai_22-08-2026.pdf");
    let f2 = tmp.path().join("BS_Mumbai_23-08-2026.pdf");
    let non_pdf = tmp.path().join("readme.txt");
    fs::write(&f1, b"pdf 1").unwrap();
    fs::write(&f2, b"pdf 2").unwrap();
    fs::write(&non_pdf, b"text").unwrap();

    let downloaded = list_downloaded_files(tmp.path(), None);
    assert_eq!(downloaded.len(), 2);
    assert!(downloaded.contains(&f1));
    assert!(downloaded.contains(&f2));
    assert!(!downloaded.contains(&non_pdf));
}

#[test]
fn test_identify_paper() {
    assert_eq!(
        identify_paper("BS_Mumbai_24-08-2026.pdf"),
        "Business Standard"
    );
    assert_eq!(identify_paper("IE_Mumbai_24-08-2026.pdf"), "Indian Express");
    assert_eq!(
        identify_paper("Indian_Express_Mumbai_24-08-2026.pdf"),
        "Indian Express"
    );
    assert_eq!(identify_paper("Mint_Mumbai_11-12-2026.pdf"), "Live Mint");
    assert_eq!(
        identify_paper("Mint_LiveMint_MUMBAI_20261210.pdf"),
        "Live Mint"
    );
    assert_eq!(identify_paper("TH_Delhi_11-12-2026.pdf"), "The Hindu");
    assert_eq!(
        identify_paper("The_Hindu_Delhi_11-12-2026.pdf"),
        "The Hindu"
    );
    assert_eq!(identify_paper("ET_Mumbai_11-12-2026.pdf"), "Economic Times");
    assert_eq!(
        identify_paper("FE_Mumbai_11-12-2026.pdf"),
        "Financial Express"
    );
    assert_eq!(identify_paper("Times_of_India_24-08-2026.pdf"), "Other");
}

#[test]
fn test_list_downloaded_files_filter() {
    let tmp = tempdir().unwrap();
    let f_bs = tmp.path().join("BS_Mumbai_24-08-2026.pdf");
    let f_ie = tmp.path().join("IE_Mumbai_24-08-2026.pdf");
    let f_mint = tmp.path().join("Mint_Mumbai_24-08-2026.pdf");
    let f_hindu = tmp.path().join("TH_Delhi_24-08-2026.pdf");
    let f_et = tmp.path().join("ET_Mumbai_24-08-2026.pdf");
    let f_fe = tmp.path().join("FE_Mumbai_24-08-2026.pdf");
    for (f, b) in [
        (&f_bs, b"bs".as_slice()),
        (&f_ie, b"ie".as_slice()),
        (&f_mint, b"mint".as_slice()),
        (&f_hindu, b"hindu".as_slice()),
        (&f_et, b"et".as_slice()),
        (&f_fe, b"fe".as_slice()),
    ] {
        fs::write(f, b).unwrap();
    }

    assert_eq!(list_downloaded_files(tmp.path(), Some("bs")), vec![f_bs]);
    assert_eq!(list_downloaded_files(tmp.path(), Some("ie")), vec![f_ie]);
    assert_eq!(
        list_downloaded_files(tmp.path(), Some("mint")),
        vec![f_mint]
    );
    assert_eq!(
        list_downloaded_files(tmp.path(), Some("hindu")),
        vec![f_hindu]
    );
    assert_eq!(list_downloaded_files(tmp.path(), Some("et")), vec![f_et]);
    assert_eq!(list_downloaded_files(tmp.path(), Some("fe")), vec![f_fe]);
}

#[test]
fn test_open_file_in_viewer_nonexistent() {
    let tmp = tempdir().unwrap();
    assert!(!open_file_in_viewer(&tmp.path().join("nonexistent.pdf")));
}
