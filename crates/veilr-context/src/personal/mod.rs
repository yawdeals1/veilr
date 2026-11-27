//! Personal context: the "About me" profile, the résumé and reference documents
//! (PCX-001, PCX-002, PCX-003, PCX-008, F-PC-01..03).
//!
//! [`SqlitePersonalService`] implements the contract's `PersonalService`:
//!
//! - **Profile:** typed text, at most [`PROFILE_MAX_CHARS`] characters. Saving an empty
//!   profile removes it.
//! - **Résumé:** PDF, DOCX, TXT or MD, at most [`RESUME_MAX_BYTES`]. Uploading a new one
//!   replaces the old.
//! - **Reference documents:** PDF, TXT or MD, at most [`REFERENCE_MAX_BYTES`] each and
//!   [`MAX_REFERENCES`] in total.
//!
//! Files are read into memory, their text is extracted ([`extract`]) and only that
//! text is stored; the original file is never copied or kept (PCX-002). When a file
//! yields fewer than [`MIN_TEXT_CHARS`] characters (for example a scanned PDF), the
//! upload is refused with a message asking for a text-based file (PCX-008).
//!
//! [`SqlitePersonalService::texts`] gives the context builder the profile and résumé
//! as [`CountedText`], counted once after each change and then cached, so requests
//! don't re-tokenise them (PER-003).
//!
//! Reference documents are split into chunks of [`CHUNK_TOKENS`] tokens with
//! [`CHUNK_OVERLAP_TOKENS`] overlap when they are uploaded (PCX-004), and each request
//! gets the [`MAX_CHUNKS`] best BM25 matches for its question and transcript
//! ([`crate::relevance`], PCX-005) through [`PersonalSource::context`].
//!
//! Whether personal context is used at all is the global toggle
//! (`Settings::personal.enabled`) unless the session overrides it (PCX-007): see
//! [`personal_context_on`].

pub mod extract;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use veilr_contract::{
    DocId, ErrorCode, PersonalDoc, PersonalDocKind, PersonalService, SessionId, SettingsSection,
    UserAction, UserError,
};
use veilr_store::{fts, personal as db, Store, StoreError};

use crate::builder::{PersonalContext, ReferenceChunk};
use crate::relevance::MAX_CHUNKS;
use crate::tokens::{self, CountedText, CHUNK_OVERLAP_TOKENS, CHUNK_TOKENS};
use extract::{extract_text, DocFormat, ExtractError};

/// Longest "About me" profile, in characters (PCX-001).
pub const PROFILE_MAX_CHARS: usize = 4_000;
/// Largest résumé file (PCX-002).
pub const RESUME_MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Largest reference document (PCX-003).
pub const REFERENCE_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Most reference documents (PCX-003).
pub const MAX_REFERENCES: u32 = 10;
/// Fewer extracted characters than this means extraction failed (PCX-008).
pub const MIN_TEXT_CHARS: usize = 100;

/// Name stored for the profile.
pub const PROFILE_NAME: &str = "About me";

const RESUME_FORMATS: &[DocFormat] = &[
    DocFormat::Pdf,
    DocFormat::Docx,
    DocFormat::Txt,
    DocFormat::Md,
];
const REFERENCE_FORMATS: &[DocFormat] = &[DocFormat::Pdf, DocFormat::Txt, DocFormat::Md];

/// Formats accepted for a kind of upload.
pub fn allowed_formats(kind: PersonalDocKind) -> &'static [DocFormat] {
    match kind {
        PersonalDocKind::Resume => RESUME_FORMATS,
        PersonalDocKind::Reference => REFERENCE_FORMATS,
        PersonalDocKind::Profile => &[],
    }
}

/// Size limit for a kind of upload.
pub fn max_bytes(kind: PersonalDocKind) -> u64 {
    match kind {
        PersonalDocKind::Resume => RESUME_MAX_BYTES,
        PersonalDocKind::Reference => REFERENCE_MAX_BYTES,
        PersonalDocKind::Profile => 0,
    }
}

/// What can go wrong with personal context. Messages never contain document text.
#[derive(Debug, thiserror::Error)]
pub enum PersonalError {
    /// The profile is over [`PROFILE_MAX_CHARS`].
    #[error("the profile is {chars} characters, over the {PROFILE_MAX_CHARS} limit")]
    ProfileTooLong {
        /// Characters given.
        chars: usize,
    },
    /// `upload` was called for the profile, which is typed, not uploaded.
    #[error("the profile can't be uploaded as a file")]
    ProfileUpload,
    /// The file type isn't accepted for this kind.
    #[error("unsupported file type for a {kind:?}")]
    Unsupported {
        /// Kind being uploaded.
        kind: PersonalDocKind,
    },
    /// The file is over the size limit.
    #[error("the file is {bytes} bytes, over the {limit} byte limit")]
    TooLarge {
        /// Kind being uploaded.
        kind: PersonalDocKind,
        /// File size.
        bytes: u64,
        /// The limit.
        limit: u64,
    },
    /// Already [`MAX_REFERENCES`] reference documents.
    #[error("there are already {MAX_REFERENCES} reference documents")]
    TooManyReferences,
    /// Extraction gave fewer than [`MIN_TEXT_CHARS`] characters (PCX-008).
    #[error("only {chars} characters of text were found")]
    TooLittleText {
        /// Characters found.
        chars: usize,
    },
    /// The file couldn't be parsed.
    #[error(transparent)]
    Extract(#[from] ExtractError),
    /// The file couldn't be opened or read.
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A background task died.
    #[error("background task failed")]
    Task,
}

fn formats_list(kind: PersonalDocKind) -> String {
    let labels: Vec<&str> = allowed_formats(kind).iter().map(|f| f.label()).collect();
    match labels.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        Some((last, _)) => (*last).to_string(),
        None => String::new(),
    }
}

fn kind_noun(kind: PersonalDocKind) -> &'static str {
    match kind {
        PersonalDocKind::Profile => "profile",
        PersonalDocKind::Resume => "résumé",
        PersonalDocKind::Reference => "reference document",
    }
}

fn mb(bytes: u64) -> String {
    let tenths = (bytes * 10).div_ceil(1024 * 1024);
    if tenths.is_multiple_of(10) {
        format!("{} MB", tenths / 10)
    } else {
        format!("{}.{} MB", tenths / 10, tenths % 10)
    }
}

impl From<PersonalError> for UserError {
    fn from(e: PersonalError) -> Self {
        let personal = UserAction::OpenSettings {
            section: Some(SettingsSection::Personal),
        };
        let input =
            |msg: String| UserError::new(ErrorCode::Internal, msg).with_action(personal.clone());
        match e {
            PersonalError::ProfileTooLong { chars } => input(format!(
                "Your profile is {chars} characters long, and the limit is {PROFILE_MAX_CHARS}. \
                 Shorten it and save again."
            )),
            PersonalError::ProfileUpload => input(
                "Type your profile in Settings, Personal context, instead of uploading a file."
                    .into(),
            ),
            PersonalError::Unsupported { kind } => input(format!(
                "Veilr can read {} files for a {}. Save the file in one of those formats and \
                 upload it again.",
                formats_list(kind),
                kind_noun(kind)
            )),
            PersonalError::TooLarge { kind, bytes, limit } => input(format!(
                "This file is {}, and a {} can be at most {}. Upload a smaller file, for \
                 example by removing images.",
                mb(bytes),
                kind_noun(kind),
                mb(limit)
            )),
            PersonalError::TooManyReferences => input(format!(
                "You already have {MAX_REFERENCES} reference documents. Delete one before \
                 adding another."
            )),
            PersonalError::TooLittleText { .. } => input(
                "Veilr couldn't find enough text in this file. It may be a scanned image. \
                 Upload a text-based file instead (for example, export it again as a PDF \
                 with selectable text, or save it as DOCX or TXT)."
                    .into(),
            ),
            PersonalError::Extract(ExtractError::Unreadable(fmt)) => input(format!(
                "Veilr couldn't read this {fmt} file. It may be damaged or password-protected. \
                 Save it again without a password, or upload it in another format."
            )),
            PersonalError::Extract(ExtractError::BadEncoding) => input(
                "Veilr couldn't read this text file. Save it with UTF-8 encoding and upload \
                 it again."
                    .into(),
            ),
            PersonalError::Io(_) => UserError::new(
                ErrorCode::Storage,
                "Veilr couldn't open that file. Check that it still exists and isn't open in \
                 another program, then try again.",
            )
            .with_action(UserAction::Retry),
            PersonalError::Store(e) => e.into(),
            PersonalError::Task => UserError::new(
                ErrorCode::Internal,
                "Something went wrong while reading the file. Try again.",
            )
            .with_action(UserAction::Retry),
        }
    }
}

/// Checks a typed profile and returns it trimmed (PCX-001).
pub fn validate_profile(text: &str) -> Result<String, PersonalError> {
    let text = text.trim();
    let chars = text.chars().count();
    if chars > PROFILE_MAX_CHARS {
        return Err(PersonalError::ProfileTooLong { chars });
    }
    Ok(text.to_string())
}

/// A file read and extracted, ready to store.
#[derive(Debug)]
pub struct ExtractedDoc {
    /// File name shown in the UI.
    pub name: String,
    /// Extracted, normalised text.
    pub text: String,
    /// Search chunks (PCX-004); reference documents only, empty otherwise.
    pub chunks: Vec<String>,
}

/// Splits a reference document's text into search chunks (PCX-004). Blocking for long
/// text.
pub fn chunk_reference(text: &str) -> Vec<String> {
    tokens::chunk(text, CHUNK_TOKENS, CHUNK_OVERLAP_TOKENS)
}

/// Whether personal context is on for a request (PCX-007): the session's own setting
/// when there is a session, otherwise the global toggle. A session's setting starts as
/// the global toggle when the session starts, and the user can change it for that
/// session only.
pub fn personal_context_on(global: bool, session: Option<bool>) -> bool {
    session.unwrap_or(global)
}

/// Reads and extracts a file for `kind`, enforcing type, size and minimum-text rules.
/// Blocking: call it from a blocking thread.
pub fn read_upload(path: &Path, kind: PersonalDocKind) -> Result<ExtractedDoc, PersonalError> {
    if kind == PersonalDocKind::Profile {
        return Err(PersonalError::ProfileUpload);
    }
    let format = path
        .extension()
        .and_then(|e| e.to_str())
        .and_then(DocFormat::from_extension)
        .filter(|f| allowed_formats(kind).contains(f))
        .ok_or(PersonalError::Unsupported { kind })?;
    let limit = max_bytes(kind);
    let bytes = std::fs::metadata(path)?.len();
    if bytes > limit {
        return Err(PersonalError::TooLarge { kind, bytes, limit });
    }
    // Read at most one byte past the limit, in case the file grew since `metadata`.
    let mut data = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(std::fs::File::open(path)?, limit + 1),
        &mut data,
    )?;
    if data.len() as u64 > limit {
        return Err(PersonalError::TooLarge {
            kind,
            bytes: data.len() as u64,
            limit,
        });
    }
    let text = extract_text(format, &data)?;
    let chars = text.chars().count();
    if chars < MIN_TEXT_CHARS {
        return Err(PersonalError::TooLittleText { chars });
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Document".into());
    let chunks = if kind == PersonalDocKind::Reference {
        chunk_reference(&text)
    } else {
        Vec::new()
    };
    Ok(ExtractedDoc { name, text, chunks })
}

/// Where the Assistant gets personal context from (PCX-005..007). Implemented by
/// [`SqlitePersonalService`]; tests use their own.
#[async_trait]
pub trait PersonalSource: Send + Sync {
    /// Profile, résumé and the best reference chunks for `terms` (from
    /// [`crate::relevance::query_terms`]).
    async fn context(&self, terms: &[String]) -> Result<PersonalContext, UserError>;
    /// The session's personal-context setting, or `None` when unknown.
    async fn session_override(&self, session: SessionId) -> Option<bool>;
}

/// Profile and résumé as the context builder takes them, counted once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PersonalTexts {
    /// "About me" text.
    pub profile: Option<CountedText>,
    /// Résumé text.
    pub resume: Option<CountedText>,
}

impl PersonalTexts {
    /// Personal context for a request, without reference chunks.
    pub fn to_context(&self) -> PersonalContext {
        PersonalContext {
            profile: self.profile.clone(),
            resume: self.resume.clone(),
            chunks: Vec::new(),
        }
    }

    /// Neither a profile nor a résumé is stored.
    pub fn is_empty(&self) -> bool {
        self.profile.is_none() && self.resume.is_none()
    }
}

/// The real [`PersonalService`], over the Veilr database.
pub struct SqlitePersonalService {
    store: Store,
    cache: Mutex<Option<Arc<PersonalTexts>>>,
    /// Reference documents stored before chunking existed have been chunked.
    backfilled: AtomicBool,
}

impl std::fmt::Debug for SqlitePersonalService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlitePersonalService")
            .finish_non_exhaustive()
    }
}

async fn blocking<T, F>(f: F) -> Result<T, PersonalError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, PersonalError> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| PersonalError::Task)?
}

impl SqlitePersonalService {
    /// A service over `store`.
    pub fn new(store: Store) -> Self {
        Self {
            store,
            cache: Mutex::new(None),
            backfilled: AtomicBool::new(false),
        }
    }

    fn invalidate(&self) {
        if let Ok(mut c) = self.cache.lock() {
            *c = None;
        }
    }

    async fn list_docs(&self) -> Result<Vec<PersonalDoc>, PersonalError> {
        let store = self.store.clone();
        blocking(move || Ok(db::list_docs(&store.reader()?)?)).await
    }

    /// The profile and résumé, token-counted. Cached until the next change.
    pub async fn texts(&self) -> Result<Arc<PersonalTexts>, UserError> {
        if let Some(t) = self.cache.lock().ok().and_then(|c| c.clone()) {
            return Ok(t);
        }
        let store = self.store.clone();
        let texts = blocking(move || {
            let conn = store.reader()?;
            let profile = db::latest_text(&conn, PersonalDocKind::Profile)?;
            let resume = db::latest_text(&conn, PersonalDocKind::Resume)?;
            Ok(PersonalTexts {
                profile: profile.map(CountedText::new),
                resume: resume.map(CountedText::new),
            })
        })
        .await?;
        let texts = Arc::new(texts);
        if let Ok(mut c) = self.cache.lock() {
            *c = Some(texts.clone());
        }
        Ok(texts)
    }

    /// Chunks reference documents that have none yet (stored before chunking existed).
    /// Runs once per launch, on the first chunk search.
    async fn backfill_chunks(&self) -> Result<(), PersonalError> {
        if self.backfilled.load(Ordering::Acquire) {
            return Ok(());
        }
        let store = self.store.clone();
        let docs = blocking(move || {
            let missing = db::references_without_chunks(&store.reader()?)?;
            Ok(missing
                .into_iter()
                .map(|(id, text)| (id, chunk_reference(&text)))
                .collect::<Vec<_>>())
        })
        .await?;
        if !docs.is_empty() {
            tracing::info!(docs = docs.len(), "chunking older reference documents");
            self.store
                .writer()
                .call(move |conn| {
                    let tx = conn.transaction()?;
                    for (id, chunks) in &docs {
                        db::insert_chunks(&tx, *id, chunks)?;
                    }
                    tx.commit()?;
                    Ok(())
                })
                .await?;
        }
        self.backfilled.store(true, Ordering::Release);
        Ok(())
    }

    /// The best reference chunks for `terms`, best first, at most [`MAX_CHUNKS`]
    /// (PCX-005).
    pub async fn relevant_chunks(
        &self,
        terms: &[String],
    ) -> Result<Vec<ReferenceChunk>, UserError> {
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        self.backfill_chunks().await?;
        let store = self.store.clone();
        let terms = terms.to_vec();
        let hits = blocking(move || {
            Ok(fts::search_chunks(
                &store.reader()?,
                &terms,
                u32::try_from(MAX_CHUNKS).unwrap_or(3),
            )?)
        })
        .await?;
        Ok(hits
            .into_iter()
            .map(|h| ReferenceChunk {
                source: h.doc_name,
                text: h.text,
            })
            .collect())
    }

    /// Turns personal context on or off for one session (PCX-007). Returns whether the
    /// session exists.
    pub async fn set_session_enabled(
        &self,
        session: SessionId,
        on: bool,
    ) -> Result<bool, UserError> {
        Ok(self
            .store
            .writer()
            .call(move |conn| db::set_session_personal_context(conn, session, on))
            .await
            .map_err(PersonalError::from)?)
    }

    /// The text of one document, for the Settings preview.
    pub async fn text(&self, id: DocId) -> Result<Option<String>, UserError> {
        let store = self.store.clone();
        Ok(blocking(move || Ok(db::doc_text(&store.reader()?, id)?)).await?)
    }
}

#[async_trait]
impl PersonalService for SqlitePersonalService {
    async fn set_profile(&self, text: String) -> Result<Vec<PersonalDoc>, UserError> {
        let text = validate_profile(&text)?;
        self.store
            .writer()
            .call(move |conn| {
                if text.is_empty() {
                    db::delete_kind(conn, PersonalDocKind::Profile)?;
                } else {
                    db::insert_doc(conn, PersonalDocKind::Profile, PROFILE_NAME, &text)?;
                }
                Ok(())
            })
            .await
            .map_err(PersonalError::from)?;
        self.invalidate();
        Ok(self.list_docs().await?)
    }

    async fn upload(
        &self,
        path: PathBuf,
        kind: PersonalDocKind,
    ) -> Result<Vec<PersonalDoc>, UserError> {
        if kind == PersonalDocKind::Reference {
            let store = self.store.clone();
            let n = blocking(move || {
                Ok(db::count_kind(
                    &store.reader()?,
                    PersonalDocKind::Reference,
                )?)
            })
            .await?;
            if n >= MAX_REFERENCES {
                return Err(PersonalError::TooManyReferences.into());
            }
        }
        let doc = blocking(move || read_upload(&path, kind)).await;
        let doc = match doc {
            Ok(d) => d,
            Err(e) => {
                tracing::info!(kind = ?kind, error = %e, "personal document upload refused");
                return Err(e.into());
            }
        };
        tracing::info!(kind = ?kind, chars = doc.text.chars().count(), "personal document stored");
        self.store
            .writer()
            .call(move |conn| {
                db::insert_doc_with_chunks(conn, kind, &doc.name, &doc.text, &doc.chunks)
            })
            .await
            .map_err(PersonalError::from)?;
        self.invalidate();
        Ok(self.list_docs().await?)
    }

    async fn list(&self) -> Result<Vec<PersonalDoc>, UserError> {
        Ok(self.list_docs().await?)
    }

    async fn delete(&self, id: DocId) -> Result<Vec<PersonalDoc>, UserError> {
        // Deleting something already gone is not an error: the UI just refreshes.
        self.store
            .writer()
            .call(move |conn| db::delete_doc(conn, id))
            .await
            .map_err(PersonalError::from)?;
        self.invalidate();
        Ok(self.list_docs().await?)
    }
}

#[async_trait]
impl PersonalSource for SqlitePersonalService {
    async fn context(&self, terms: &[String]) -> Result<PersonalContext, UserError> {
        let mut ctx = self.texts().await?.to_context();
        ctx.chunks = self.relevant_chunks(terms).await?;
        Ok(ctx)
    }

    async fn session_override(&self, session: SessionId) -> Option<bool> {
        let store = self.store.clone();
        blocking(move || Ok(db::session_personal_context(&store.reader()?, session)?))
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "couldn't read the session's personal-context setting");
                None
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_setting_overrides_the_global_toggle() {
        assert!(personal_context_on(true, None));
        assert!(!personal_context_on(false, None));
        assert!(!personal_context_on(true, Some(false)));
        assert!(personal_context_on(false, Some(true)));
    }

    #[test]
    fn profile_limit_is_4000_characters_not_bytes() {
        let ok = "é".repeat(PROFILE_MAX_CHARS);
        assert_eq!(validate_profile(&format!("  {ok}  ")).unwrap(), ok);
        let long = "a".repeat(PROFILE_MAX_CHARS + 1);
        assert!(matches!(
            validate_profile(&long),
            Err(PersonalError::ProfileTooLong { chars: 4_001 })
        ));
    }

    #[test]
    fn user_messages_are_plain_and_actionable() {
        let m = |e: PersonalError| UserError::from(e).message;
        assert_eq!(
            m(PersonalError::Unsupported {
                kind: PersonalDocKind::Resume
            }),
            "Veilr can read PDF, DOCX, TXT or MD files for a résumé. Save the file in one of \
             those formats and upload it again."
        );
        assert!(m(PersonalError::Unsupported {
            kind: PersonalDocKind::Reference
        })
        .contains("PDF, TXT or MD files for a reference document"));
        assert!(m(PersonalError::TooLarge {
            kind: PersonalDocKind::Resume,
            bytes: 6 * 1024 * 1024 + 1,
            limit: RESUME_MAX_BYTES
        })
        .contains("This file is 6.1 MB, and a résumé can be at most 5 MB."));
        assert!(m(PersonalError::TooLittleText { chars: 3 }).contains("text-based file"));
        let e = UserError::from(PersonalError::TooManyReferences);
        assert_eq!(
            e.action,
            Some(UserAction::OpenSettings {
                section: Some(SettingsSection::Personal)
            })
        );
    }
}
