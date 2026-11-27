//! B4-06: reference documents are chunked on upload and the best BM25 matches for a
//! request are picked (PCX-004, PCX-005, PCX-007).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;

use common::{open_store, open_store_with_session};
use veilr_context::relevance::{query_terms, MAX_CHUNKS};
use veilr_context::tokens::{self, CHUNK_TOKENS};
use veilr_context::{PersonalSource, SqlitePersonalService};
use veilr_contract::{PersonalDocKind, PersonalService, SessionId};

/// Filler that matches none of the test queries.
fn filler(words: usize, seed: &str) -> String {
    (0..words)
        .map(|i| format!("{seed}{}", i % 97))
        .collect::<Vec<_>>()
        .join(" ")
}

fn write(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

/// A long runbook (many chunks) with one passage about payment retries in the
/// middle, and a short glossary about tax mapping.
async fn upload_docs(svc: &SqlitePersonalService, dir: &Path) -> String {
    let passage = "When the payment provider times out during the cutover, retry the \
                   charge with exponential backoff and jitter, at most three times, then \
                   park the invoice for manual review.";
    let runbook = format!(
        "{}\n\n{passage}\n\n{}",
        filler(1_500, "alpha"),
        filler(1_500, "beta")
    );
    let glossary = format!(
        "Tax mapping: legacy euro invoices carry VAT in a free-text field. Finance maps it \
         to tax_code before migration. {}",
        filler(100, "gamma")
    );
    svc.upload(
        write(dir, "runbook.md", &runbook),
        PersonalDocKind::Reference,
    )
    .await
    .unwrap();
    svc.upload(
        write(dir, "glossary.txt", &glossary),
        PersonalDocKind::Reference,
    )
    .await
    .unwrap();
    passage.to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn ranking_returns_the_chunk_that_answers_the_question() {
    let (dir, store) = open_store();
    let svc = SqlitePersonalService::new(store.clone());
    let passage = upload_docs(&svc, dir.path()).await;

    // The runbook was chunked: 3,000 filler words is several 500-token chunks.
    let n: u32 = store
        .reader()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM personal_chunks", [], |r| r.get(0))
        .unwrap();
    assert!(n >= 6, "{n} chunks");

    let terms = query_terms(
        Some("What do we do if the payment provider times out?"),
        &["[00:41] Them: how would you handle retries during the cutover?"],
    );
    let chunks = svc.relevant_chunks(&terms).await.unwrap();
    assert!(!chunks.is_empty() && chunks.len() <= MAX_CHUNKS);
    assert_eq!(chunks[0].source, "runbook.md");
    assert!(chunks[0].text.contains(&passage), "{}", chunks[0].text);
    assert!(tokens::count(&chunks[0].text) <= CHUNK_TOKENS);

    // A different topic finds the other document.
    let terms = query_terms(Some("How is VAT mapped on the euro invoices?"), &[]);
    let chunks = svc.relevant_chunks(&terms).await.unwrap();
    assert_eq!(chunks[0].source, "glossary.txt");

    // Nothing relevant: no chunks, and no error.
    let terms = query_terms(Some("zebra quokka"), &[]);
    assert!(svc.relevant_chunks(&terms).await.unwrap().is_empty());
    assert!(svc.relevant_chunks(&[]).await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn context_has_profile_resume_and_chunks_and_deleting_a_doc_drops_its_chunks() {
    let (dir, store) = open_store();
    let svc = SqlitePersonalService::new(store.clone());
    svc.set_profile("I lead the billing team.".into())
        .await
        .unwrap();
    upload_docs(&svc, dir.path()).await;

    let terms = query_terms(Some("payment retries"), &[]);
    let ctx = svc.context(&terms).await.unwrap();
    assert_eq!(
        ctx.profile.as_ref().map(|p| p.text()),
        Some("I lead the billing team.")
    );
    assert_eq!(ctx.chunks[0].source, "runbook.md");

    let docs = svc.list().await.unwrap();
    let runbook = docs.iter().find(|d| d.name == "runbook.md").unwrap().id;
    svc.delete(runbook).await.unwrap();
    let ctx = svc.context(&terms).await.unwrap();
    assert!(ctx.chunks.iter().all(|c| c.source != "runbook.md"));
}

#[tokio::test(flavor = "multi_thread")]
async fn older_reference_documents_are_chunked_on_first_search() {
    let (_dir, store) = open_store();
    let text = format!(
        "Cutover checklist: freeze deploys. {}",
        filler(200, "delta")
    );
    store
        .writer()
        .call(move |conn| {
            veilr_store::personal::insert_doc(conn, PersonalDocKind::Reference, "old.md", &text)
        })
        .await
        .unwrap();
    let svc = SqlitePersonalService::new(store);
    let chunks = svc
        .relevant_chunks(&query_terms(Some("freeze deploys"), &[]))
        .await
        .unwrap();
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].source, "old.md");
}

#[tokio::test(flavor = "multi_thread")]
async fn per_session_override() {
    // The helper writes with `call_blocking`, which must run off the async threads.
    let (_dir, store, session) = tokio::task::spawn_blocking(open_store_with_session)
        .await
        .unwrap();
    let svc = SqlitePersonalService::new(store);
    assert_eq!(svc.session_override(session).await, Some(true));
    assert!(svc.set_session_enabled(session, false).await.unwrap());
    assert_eq!(svc.session_override(session).await, Some(false));
    assert_eq!(svc.session_override(SessionId::new()).await, None);
    assert!(!svc
        .set_session_enabled(SessionId::new(), true)
        .await
        .unwrap());
}
