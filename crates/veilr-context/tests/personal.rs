//! B4-05: personal context — profile, résumé and reference documents
//! (PCX-001, PCX-002, PCX-003, PCX-008, F-PC-01..03).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};

use common::open_store;
use veilr_context::personal::extract::{extract_text, DocFormat};
use veilr_context::personal::{
    read_upload, PersonalError, MAX_REFERENCES, PROFILE_MAX_CHARS, RESUME_MAX_BYTES,
};
use veilr_context::SqlitePersonalService;
use veilr_contract::{PersonalDocKind, PersonalService, UserAction};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/personal")
        .join(name)
}

fn extract(name: &str, format: DocFormat) -> String {
    extract_text(format, &std::fs::read(fixture(name)).unwrap()).unwrap()
}

#[test]
fn parses_a_text_pdf() {
    let text = extract("resume.pdf", DocFormat::Pdf);
    assert!(
        text.contains("Alex Example - Senior Backend Engineer"),
        "{text}"
    );
    assert!(text.contains("billing platform rewrite in Rust"), "{text}");
    assert!(text.contains("Skills: Rust, Go, SQL"), "{text}");
    assert!(text.chars().count() > 300);
}

#[test]
fn parses_a_docx_with_tabs_breaks_and_tables() {
    let text = extract("resume.docx", DocFormat::Docx);
    assert!(
        text.starts_with("Alex Example\nSenior Backend Engineer Rust & Go\nalex@example.com\n\n"),
        "{text}"
    );
    assert!(text.contains("Cut failed payments by 30 percent"), "{text}");
    assert!(text.contains("Skills Rust, Go, SQL"), "{text}");
}

#[test]
fn parses_txt_with_bom_and_crlf_and_md() {
    let txt = extract("resume.txt", DocFormat::Txt);
    assert!(txt.starts_with("Alex Example"), "BOM removed: {txt:?}");
    assert!(!txt.contains('\r'));
    assert_eq!(txt.lines().count(), 5);
    let md = extract("notes.md", DocFormat::Md);
    assert!(
        md.starts_with("# Cutover runbook\n\n## Retries\n\n- Use exponential backoff"),
        "{md}"
    );
}

#[test]
fn scanned_pdf_is_refused_with_a_message_asking_for_a_text_based_file() {
    // The PDF parses, but there is no text layer.
    assert!(extract("scanned.pdf", DocFormat::Pdf).chars().count() < 100);

    let err = read_upload(&fixture("scanned.pdf"), PersonalDocKind::Resume).unwrap_err();
    assert!(
        matches!(err, PersonalError::TooLittleText { .. }),
        "{err:?}"
    );
    let user: veilr_contract::UserError = err.into();
    assert!(
        user.message.contains("couldn't find enough text"),
        "{}",
        user.message
    );
    assert!(user.message.contains("text-based file"), "{}", user.message);

    // The same rule applies to tiny text files.
    let err = read_upload(&fixture("tiny.txt"), PersonalDocKind::Reference).unwrap_err();
    assert!(matches!(err, PersonalError::TooLittleText { .. }));
}

#[test]
fn file_type_and_size_rules() {
    // DOCX is accepted for a résumé but not for a reference document (PCX-003).
    assert!(read_upload(&fixture("resume.docx"), PersonalDocKind::Resume).is_ok());
    assert!(matches!(
        read_upload(&fixture("resume.docx"), PersonalDocKind::Reference),
        Err(PersonalError::Unsupported { .. })
    ));
    assert!(matches!(
        read_upload(&fixture("notes.md"), PersonalDocKind::Profile),
        Err(PersonalError::ProfileUpload)
    ));

    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("cv.doc");
    std::fs::write(&doc, b"old word format").unwrap();
    assert!(matches!(
        read_upload(&doc, PersonalDocKind::Resume),
        Err(PersonalError::Unsupported { .. })
    ));

    let big = dir.path().join("big.txt");
    let line = "A line of plain text that is long enough to matter.\n";
    let reps = usize::try_from(RESUME_MAX_BYTES).unwrap() / line.len() + 1;
    std::fs::write(&big, line.repeat(reps)).unwrap();
    assert!(matches!(
        read_upload(&big, PersonalDocKind::Resume),
        Err(PersonalError::TooLarge { .. })
    ));
    // The same file is fine as a reference document (10 MB limit).
    assert!(read_upload(&big, PersonalDocKind::Reference).is_ok());

    assert!(matches!(
        read_upload(&dir.path().join("missing.pdf"), PersonalDocKind::Resume),
        Err(PersonalError::Io(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn service_stores_text_only_and_enforces_limits() {
    let (_dir, store) = open_store();
    let svc = SqlitePersonalService::new(store.clone());
    assert!(svc.list().await.unwrap().is_empty());
    assert!(svc.texts().await.unwrap().is_empty());

    // Profile: saved, replaced, length-checked, removed when emptied.
    let docs = svc
        .set_profile("  I lead a payments team.  ".into())
        .await
        .unwrap();
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].kind, PersonalDocKind::Profile);
    assert_eq!(docs[0].name, "About me");
    assert_eq!(docs[0].char_count, 23);
    let too_long = svc
        .set_profile("x".repeat(PROFILE_MAX_CHARS + 1))
        .await
        .unwrap_err();
    assert!(
        too_long.message.contains("limit is 4000"),
        "{}",
        too_long.message
    );
    assert!(matches!(
        too_long.action,
        Some(UserAction::OpenSettings { .. })
    ));

    // Résumé: the PDF's text is stored, and a new résumé replaces it.
    let docs = svc
        .upload(fixture("resume.pdf"), PersonalDocKind::Resume)
        .await
        .unwrap();
    let resume = docs
        .iter()
        .find(|d| d.kind == PersonalDocKind::Resume)
        .unwrap();
    assert_eq!(resume.name, "resume.pdf");
    let stored = svc.text(resume.id).await.unwrap().unwrap();
    assert!(stored.contains("billing platform rewrite"));
    assert!(!stored.starts_with("%PDF"), "text only, never the file");

    // The builder sees profile and résumé, counted.
    let texts = svc.texts().await.unwrap();
    assert_eq!(
        texts.profile.as_ref().unwrap().text(),
        "I lead a payments team."
    );
    assert!(texts.resume.as_ref().unwrap().tokens() > 50);

    let docs = svc
        .upload(fixture("resume.docx"), PersonalDocKind::Resume)
        .await
        .unwrap();
    let resumes: Vec<_> = docs
        .iter()
        .filter(|d| d.kind == PersonalDocKind::Resume)
        .collect();
    assert_eq!(resumes.len(), 1);
    assert_eq!(resumes[0].name, "resume.docx");
    // The cache was dropped on change.
    let texts = svc.texts().await.unwrap();
    assert!(texts
        .resume
        .as_ref()
        .unwrap()
        .text()
        .contains("alex@example.com"));

    // A scanned résumé is refused and the existing one stays.
    let err = svc
        .upload(fixture("scanned.pdf"), PersonalDocKind::Resume)
        .await
        .unwrap_err();
    assert!(err.message.contains("text-based file"));
    assert_eq!(svc.list().await.unwrap().len(), 2);

    // References: up to 10.
    for _ in 0..MAX_REFERENCES {
        svc.upload(fixture("notes.md"), PersonalDocKind::Reference)
            .await
            .unwrap();
    }
    let err = svc
        .upload(fixture("notes.md"), PersonalDocKind::Reference)
        .await
        .unwrap_err();
    assert!(err.message.contains("already have 10 reference documents"));

    // Delete one; deleting it again is harmless.
    let docs = svc.list().await.unwrap();
    assert_eq!(docs.len(), 2 + 10);
    let last = docs.last().unwrap().id;
    assert_eq!(svc.delete(last).await.unwrap().len(), 11);
    assert_eq!(svc.delete(last).await.unwrap().len(), 11);

    // Clearing the profile removes it.
    let docs = svc.set_profile("   ".into()).await.unwrap();
    assert!(docs.iter().all(|d| d.kind != PersonalDocKind::Profile));
    assert!(svc.texts().await.unwrap().profile.is_none());

    // The database holds no copy of any original file.
    let conn = store.reader().unwrap();
    let pdf_like: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM personal_docs WHERE text LIKE '%PDF-%' OR text LIKE 'PK%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(pdf_like, 0);
}
