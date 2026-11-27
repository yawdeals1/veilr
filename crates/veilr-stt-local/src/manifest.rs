//! The whisper model manifest shipped with the app (STT-002, STT-003, LIC-003).
//!
//! Files are the GGML conversions published by the whisper.cpp project on Hugging Face.
//! URLs are pinned to one repository commit, so a file can't change under a checksum.
//! Sizes and SHA-256 values come from that commit's Git LFS metadata
//! (`https://huggingface.co/api/models/ggerganov/whisper.cpp/tree/main`, checked
//! 27 November 2026). The weights are OpenAI's Whisper models, MIT-licensed.

/// Model used when settings name none (STT-002: `base.en`, q5).
pub const DEFAULT_MODEL_ID: &str = "base.en-q5";

/// Hugging Face commit every URL is pinned to.
pub const MANIFEST_REVISION: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";

/// License shown in the model picker (LIC-003).
pub const WHISPER_LICENSE_URL: &str = "https://github.com/openai/whisper/blob/main/LICENSE";

const BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve";

/// One downloadable model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelEntry {
    /// Id used in settings, for example `base.en-q5`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// File name on disk.
    pub file_name: String,
    /// Download URL.
    pub url: String,
    /// Exact file size.
    pub size_bytes: u64,
    /// Lower-case hex SHA-256 of the file (SEC-006).
    pub sha256: String,
    /// Supports languages other than English.
    pub multilingual: bool,
    /// License page (LIC-003).
    pub license_url: String,
}

/// (id, display name, file, size, sha256)
const MODELS: &[(&str, &str, &str, u64, &str)] = &[
    (
        "tiny.en",
        "Tiny, English",
        "ggml-tiny.en.bin",
        77_704_715,
        "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f",
    ),
    (
        "tiny.en-q5",
        "Tiny, English (q5, smaller)",
        "ggml-tiny.en-q5_1.bin",
        32_166_155,
        "c77c5766f1cef09b6b7d47f21b546cbddd4157886b3b5d6d4f709e91e66c7c2b",
    ),
    (
        "tiny.en-q8",
        "Tiny, English (q8)",
        "ggml-tiny.en-q8_0.bin",
        43_550_795,
        "5bc2b3860aa151a4c6e7bb095e1fcce7cf12c7b020ca08dcec0c6d018bb7dd94",
    ),
    (
        "base.en",
        "Base, English",
        "ggml-base.en.bin",
        147_964_211,
        "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002",
    ),
    (
        "base.en-q5",
        "Base, English (q5, recommended)",
        "ggml-base.en-q5_1.bin",
        59_721_011,
        "4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f",
    ),
    (
        "base.en-q8",
        "Base, English (q8)",
        "ggml-base.en-q8_0.bin",
        81_781_811,
        "a4d4a0768075e13cfd7e19df3ae2dbc4a68d37d36a7dad45e8410c9a34f8c87e",
    ),
    (
        "small.en",
        "Small, English",
        "ggml-small.en.bin",
        487_614_201,
        "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d",
    ),
    (
        "small.en-q5",
        "Small, English (q5)",
        "ggml-small.en-q5_1.bin",
        190_098_681,
        "bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30",
    ),
    (
        "small.en-q8",
        "Small, English (q8)",
        "ggml-small.en-q8_0.bin",
        264_477_561,
        "67a179f608ea6114bd3fdb9060e762b588a3fb3bd00c4387971be4d177958067",
    ),
    (
        "base",
        "Base, multilingual",
        "ggml-base.bin",
        147_951_465,
        "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
    ),
    (
        "base-q5",
        "Base, multilingual (q5)",
        "ggml-base-q5_1.bin",
        59_707_625,
        "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
    ),
    (
        "base-q8",
        "Base, multilingual (q8)",
        "ggml-base-q8_0.bin",
        81_768_585,
        "c577b9a86e7e048a0b7eada054f4dd79a56bbfa911fbdacf900ac5b567cbb7d9",
    ),
    (
        "small",
        "Small, multilingual",
        "ggml-small.bin",
        487_601_967,
        "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
    ),
    (
        "small-q5",
        "Small, multilingual (q5)",
        "ggml-small-q5_1.bin",
        190_085_487,
        "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
    ),
    (
        "small-q8",
        "Small, multilingual (q8)",
        "ggml-small-q8_0.bin",
        264_464_607,
        "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f",
    ),
];

/// Every model Veilr can download, smallest family first.
pub fn builtin_manifest() -> Vec<ModelEntry> {
    MODELS
        .iter()
        .map(|&(id, name, file, size, sha)| ModelEntry {
            id: id.into(),
            name: name.into(),
            file_name: file.into(),
            url: format!("{BASE_URL}/{MANIFEST_REVISION}/{file}"),
            size_bytes: size,
            sha256: sha.into(),
            multilingual: !id.contains(".en"),
            license_url: WHISPER_LICENSE_URL.into(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_covers_stt_002() {
        let m = builtin_manifest();
        for family in ["tiny.en", "base.en", "small.en", "base", "small"] {
            for suffix in ["", "-q5", "-q8"] {
                let id = format!("{family}{suffix}");
                assert!(m.iter().any(|e| e.id == id), "missing {id}");
            }
        }
        assert!(m.iter().any(|e| e.id == DEFAULT_MODEL_ID));
    }

    #[test]
    fn entries_are_well_formed() {
        let m = builtin_manifest();
        let mut ids: Vec<_> = m.iter().map(|e| e.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), m.len(), "duplicate ids");
        for e in &m {
            assert_eq!(e.sha256.len(), 64, "{}", e.id);
            assert!(e
                .sha256
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            assert!(e.url.starts_with("https://huggingface.co/"));
            assert!(e.url.contains(MANIFEST_REVISION));
            assert!(e.url.ends_with(&e.file_name));
            assert!(e.size_bytes > 10_000_000);
            assert_eq!(e.multilingual, !e.id.contains(".en"));
        }
    }
}
