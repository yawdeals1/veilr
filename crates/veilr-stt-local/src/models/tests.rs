use std::sync::Arc;

use sha2::{Digest, Sha256};
use veilr_contract::mock::RecordingEventSink;
use veilr_contract::{CoreEvent, DownloadStatus};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use super::*;

fn body() -> Vec<u8> {
    (0..300_000u32).map(|i| (i % 251) as u8).collect()
}

fn entry(server: &MockServer, data: &[u8]) -> ModelEntry {
    ModelEntry {
        id: "test.en".into(),
        name: "Test".into(),
        file_name: "ggml-test.bin".into(),
        url: format!("{}/ggml-test.bin", server.uri()),
        size_bytes: data.len() as u64,
        sha256: hex(&Sha256::digest(data)),
        multilingual: false,
        license_url: "https://example.invalid/license".into(),
    }
}

fn manager(dir: &Path, e: ModelEntry, events: Arc<RecordingEventSink>) -> ModelManager {
    let mut m = ModelManager::with_manifest(dir, vec![e], events);
    m.set_retry_delays(vec![Duration::ZERO; 3]);
    m
}

fn statuses(events: &RecordingEventSink) -> Vec<DownloadStatus> {
    let mut v: Vec<_> = events
        .events()
        .into_iter()
        .filter_map(|e| match e {
            CoreEvent::ModelDownload(p) => Some(p.status),
            _ => None,
        })
        .collect();
    v.dedup();
    v
}

/// Answers `Range: bytes=N-` with 206 and the rest of `data`.
struct RangeResponder(Vec<u8>);

impl Respond for RangeResponder {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let start = req
            .headers
            .get("range")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("bytes="))
            .and_then(|v| v.trim_end_matches('-').parse::<usize>().ok());
        match start {
            Some(s) => ResponseTemplate::new(206).set_body_bytes(self.0[s..].to_vec()),
            None => ResponseTemplate::new(200).set_body_bytes(self.0.clone()),
        }
    }
}

#[tokio::test]
async fn downloads_verifies_and_lists() {
    let server = MockServer::start().await;
    let data = body();
    Mock::given(method("GET"))
        .and(path("/ggml-test.bin"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(data.clone()))
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let events = RecordingEventSink::new();
    let m = manager(dir.path(), entry(&server, &data), events.clone());

    assert!(!m.list().await[0].downloaded);
    assert!(matches!(
        m.verified_path("test.en").await,
        Err(ModelError::NotDownloaded(_))
    ));

    let p = m.download("test.en").await.unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), data);
    assert!(!dir.path().join("ggml-test.bin.part").exists());
    assert!(m.list().await[0].downloaded);
    assert_eq!(m.verified_path("test.en").await.unwrap(), p);
    assert_eq!(
        statuses(&events),
        vec![
            DownloadStatus::Downloading,
            DownloadStatus::Verifying,
            DownloadStatus::Done
        ]
    );
    let last = events.events().pop().unwrap();
    assert!(matches!(last, CoreEvent::ModelDownload(p) if p.bytes_done == data.len() as u64));

    // Already present and valid: no second request (`expect(1)`), just Done.
    m.download("test.en").await.unwrap();
}

#[tokio::test]
async fn resumes_a_partial_download_with_range() {
    let server = MockServer::start().await;
    let data = body();
    Mock::given(method("GET"))
        .and(header("range", "bytes=100000-"))
        .respond_with(RangeResponder(data.clone()))
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("ggml-test.bin.part"), &data[..100_000]).unwrap();
    let m = manager(dir.path(), entry(&server, &data), RecordingEventSink::new());

    let p = m.download("test.en").await.unwrap();
    assert_eq!(std::fs::read(p).unwrap(), data);
}

#[tokio::test]
async fn a_server_ignoring_range_restarts_the_file() {
    let server = MockServer::start().await;
    let data = body();
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(data.clone()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("ggml-test.bin.part"), vec![9u8; 5_000]).unwrap();
    let m = manager(dir.path(), entry(&server, &data), RecordingEventSink::new());

    let p = m.download("test.en").await.unwrap();
    assert_eq!(std::fs::read(p).unwrap(), data);
}

#[tokio::test]
async fn retries_server_errors_then_resumes() {
    let server = MockServer::start().await;
    let data = body();
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(RangeResponder(data.clone()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager(dir.path(), entry(&server, &data), RecordingEventSink::new());
    m.download("test.en").await.unwrap();
}

#[tokio::test]
async fn checksum_mismatch_fails_and_discards_the_part() {
    let server = MockServer::start().await;
    let data = body();
    let mut bad = data.clone();
    bad[1234] ^= 0xff;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bad))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let events = RecordingEventSink::new();
    let m = manager(dir.path(), entry(&server, &data), events.clone());

    let err = m.download("test.en").await.unwrap_err();
    assert!(matches!(err, ModelError::Checksum(_)));
    assert!(!dir.path().join("ggml-test.bin").exists());
    assert!(!dir.path().join("ggml-test.bin.part").exists());
    assert_eq!(statuses(&events).last(), Some(&DownloadStatus::Failed));
    let ue = err.to_user_error("test.en");
    assert!(matches!(
        ue.action,
        Some(UserAction::RedownloadModel { .. })
    ));
}

#[tokio::test]
async fn a_corrupted_model_on_disk_fails_verification() {
    let server = MockServer::start().await;
    let data = body();
    let dir = tempfile::tempdir().unwrap();
    let mut bad = data.clone();
    bad[0] ^= 1;
    std::fs::write(dir.path().join("ggml-test.bin"), &bad).unwrap();
    let m = manager(dir.path(), entry(&server, &data), RecordingEventSink::new());
    assert!(matches!(
        m.verified_path("test.en").await,
        Err(ModelError::Checksum(_))
    ));
}

#[tokio::test]
async fn not_found_is_not_retried() {
    let server = MockServer::start().await;
    let data = body();
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager(dir.path(), entry(&server, &data), RecordingEventSink::new());
    assert!(matches!(
        m.download("test.en").await,
        Err(ModelError::Http(404))
    ));
}

#[tokio::test]
async fn cancel_keeps_the_part_and_delete_removes_everything() {
    let server = MockServer::start().await;
    let data = body();
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(data.clone())
                .set_delay(Duration::from_secs(5)),
        )
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("ggml-test.bin.part"), &data[..10]).unwrap();
    let events = RecordingEventSink::new();
    let m = Arc::new(manager(dir.path(), entry(&server, &data), events.clone()));

    let m2 = m.clone();
    let task = tokio::spawn(async move { m2.download("test.en").await });
    for _ in 0..100 {
        if m.is_downloading("test.en") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(matches!(
        m.download("test.en").await,
        Err(ModelError::InProgress(_))
    ));
    assert!(m.cancel("test.en"));
    assert!(matches!(task.await.unwrap(), Err(ModelError::Cancelled)));
    assert_eq!(statuses(&events).last(), Some(&DownloadStatus::Cancelled));
    assert!(dir.path().join("ggml-test.bin.part").exists());

    std::fs::write(dir.path().join("ggml-test.bin"), &data).unwrap();
    m.delete("test.en").await.unwrap();
    assert!(!dir.path().join("ggml-test.bin").exists());
    assert!(!dir.path().join("ggml-test.bin.part").exists());
    // Deleting again is fine.
    m.delete("test.en").await.unwrap();
}

#[tokio::test]
async fn unknown_ids_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let m = ModelManager::new(dir.path(), RecordingEventSink::new());
    assert!(matches!(
        m.download("huge.v9").await,
        Err(ModelError::Unknown(_))
    ));
    assert_eq!(
        m.list().await.len(),
        crate::manifest::builtin_manifest().len()
    );
}
