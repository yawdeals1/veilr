//! Text extraction from personal-context files (PCX-002, PCX-003, PCX-008).
//!
//! Supported: PDF (text layer only, via `pdf-extract`), DOCX (the main document part,
//! read with `zip` + `quick-xml`), TXT and MD (UTF-8, or UTF-16 with a byte-order
//! mark). Everything runs on bytes already in memory; nothing is written to disk.
//! Callers run this on a blocking thread: PDF parsing can take a while.
//!
//! The result is normalised: line endings become `\n`, runs of spaces and blank lines
//! are collapsed, and control characters are removed.

use std::io::Read;

use quick_xml::events::Event;
use quick_xml::Reader;

/// File formats Veilr can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocFormat {
    /// PDF with a text layer.
    Pdf,
    /// Word document (Office Open XML).
    Docx,
    /// Plain text.
    Txt,
    /// Markdown (read as plain text).
    Md,
}

impl DocFormat {
    /// The format for a file extension (case-insensitive), if supported.
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "pdf" => Some(Self::Pdf),
            "docx" => Some(Self::Docx),
            "txt" | "text" => Some(Self::Txt),
            "md" | "markdown" => Some(Self::Md),
            _ => None,
        }
    }

    /// Upper-case name for messages ("PDF").
    pub fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Docx => "DOCX",
            Self::Txt => "TXT",
            Self::Md => "MD",
        }
    }
}

/// Why text could not be extracted. Messages never include document content.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ExtractError {
    /// The file is damaged, encrypted or not really in the format its name says.
    #[error("the {0} file could not be read")]
    Unreadable(&'static str),
    /// A text file isn't valid UTF-8 or UTF-16.
    #[error("the text file isn't UTF-8 or UTF-16")]
    BadEncoding,
}

/// Largest uncompressed `word/document.xml` read from a DOCX (protects against zip
/// bombs; real documents are far smaller).
const MAX_DOCX_XML_BYTES: u64 = 64 * 1024 * 1024;

/// Extracts and normalises the text of a file's bytes.
pub fn extract_text(format: DocFormat, bytes: &[u8]) -> Result<String, ExtractError> {
    let raw = match format {
        DocFormat::Pdf => pdf_text(bytes)?,
        DocFormat::Docx => docx_text(bytes)?,
        DocFormat::Txt | DocFormat::Md => plain_text(bytes)?,
    };
    Ok(normalise(&raw))
}

fn pdf_text(bytes: &[u8]) -> Result<String, ExtractError> {
    // pdf-extract can panic on malformed files; treat that as unreadable.
    let result = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(bytes));
    match result {
        Ok(Ok(text)) => Ok(text),
        Ok(Err(e)) => {
            tracing::debug!(error = %e, "PDF text extraction failed");
            Err(ExtractError::Unreadable("PDF"))
        }
        Err(_) => {
            tracing::debug!("PDF text extraction panicked");
            Err(ExtractError::Unreadable("PDF"))
        }
    }
}

fn docx_text(bytes: &[u8]) -> Result<String, ExtractError> {
    let unreadable = |_| ExtractError::Unreadable("DOCX");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(unreadable)?;
    let entry = archive.by_name("word/document.xml").map_err(unreadable)?;
    let mut xml = String::new();
    entry
        .take(MAX_DOCX_XML_BYTES)
        .read_to_string(&mut xml)
        .map_err(|_| ExtractError::Unreadable("DOCX"))?;
    docx_xml_text(&xml).ok_or(ExtractError::Unreadable("DOCX"))
}

/// Text of a DOCX main document part: `<w:t>` runs, with paragraphs, breaks and tabs
/// turned into whitespace. Returns `None` for malformed XML.
fn docx_xml_text(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    let mut out = String::with_capacity(xml.len() / 4);
    let mut in_text = false;
    // Inside a table cell, paragraphs end with a space so a row stays on one line.
    let mut cell_depth = 0usize;
    loop {
        let para_end = if cell_depth > 0 { ' ' } else { '\n' };
        match reader.read_event().ok()? {
            Event::Start(e) => match e.local_name().as_ref() {
                "t" => in_text = true,
                "tab" => out.push('\t'),
                "br" | "cr" => out.push('\n'),
                "tc" => cell_depth += 1,
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                "tab" => out.push('\t'),
                "br" | "cr" => out.push('\n'),
                // Empty paragraphs are blank lines.
                "p" => out.push(para_end),
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "t" => in_text = false,
                "p" => out.push(para_end),
                // Table cells and rows.
                "tc" => {
                    cell_depth = cell_depth.saturating_sub(1);
                    out.push('\t');
                }
                "tr" => out.push('\n'),
                _ => {}
            },
            Event::Text(t) if in_text => out.push_str(&t.xml10_content()),
            Event::CData(t) if in_text => out.push_str(&t.into_inner()),
            Event::GeneralRef(r) if in_text => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    out.push(c);
                } else {
                    match r.into_inner().as_ref() {
                        "amp" => out.push('&'),
                        "lt" => out.push('<'),
                        "gt" => out.push('>'),
                        "quot" => out.push('"'),
                        "apos" => out.push('\''),
                        _ => {}
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Some(out)
}

fn plain_text(bytes: &[u8]) -> Result<String, ExtractError> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(rest)
            .map(str::to_string)
            .map_err(|_| ExtractError::BadEncoding);
    }
    let utf16 = |rest: &[u8], le: bool| {
        let (pairs, odd) = rest.as_chunks::<2>();
        if !odd.is_empty() {
            return Err(ExtractError::BadEncoding);
        }
        let units = pairs.iter().map(|&pair| {
            if le {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            }
        });
        char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .map_err(|_| ExtractError::BadEncoding)
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, false);
    }
    std::str::from_utf8(bytes)
        .map(str::to_string)
        .map_err(|_| ExtractError::BadEncoding)
}

/// `\n` line endings, no control characters, single spaces inside lines, at most one
/// blank line in a row, no blank lines at either end.
pub fn normalise(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(text.len());
    let mut blank_run = 0;
    for line in text.split('\n') {
        let mut cleaned = String::with_capacity(line.len());
        let mut space = false;
        for c in line.chars() {
            if c.is_whitespace() || c.is_control() {
                space = !cleaned.is_empty();
                continue;
            }
            if space {
                cleaned.push(' ');
                space = false;
            }
            cleaned.push(c);
        }
        if cleaned.is_empty() {
            blank_run += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank_run > 0 { "\n\n" } else { "\n" });
        }
        blank_run = 0;
        out.push_str(&cleaned);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_by_extension() {
        assert_eq!(DocFormat::from_extension("PDF"), Some(DocFormat::Pdf));
        assert_eq!(DocFormat::from_extension("docx"), Some(DocFormat::Docx));
        assert_eq!(DocFormat::from_extension("Md"), Some(DocFormat::Md));
        assert_eq!(DocFormat::from_extension("doc"), None);
        assert_eq!(DocFormat::from_extension(""), None);
    }

    #[test]
    fn normalises_whitespace() {
        assert_eq!(
            normalise("\r\n  Hello \t  world  \r\n\r\n\r\n\nSecond\u{0}line\n\n"),
            "Hello world\n\nSecond line"
        );
        assert_eq!(normalise("a\nb"), "a\nb");
        assert_eq!(normalise(" \n \n"), "");
    }

    #[test]
    fn plain_text_handles_boms_and_rejects_bad_bytes() {
        assert_eq!(plain_text(b"\xEF\xBB\xBFcaf\xC3\xA9").unwrap(), "café");
        let le: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("hé".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(plain_text(&le).unwrap(), "hé");
        let be: Vec<u8> = [0xFE, 0xFF]
            .into_iter()
            .chain("hé".encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        assert_eq!(plain_text(&be).unwrap(), "hé");
        assert_eq!(plain_text(b"\xFF\x00\x81"), Err(ExtractError::BadEncoding));
    }

    #[test]
    fn docx_xml_keeps_paragraphs_tabs_breaks_and_entities() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>Jane</w:t></w:r><w:r><w:t xml:space="preserve"> Doe</w:t></w:r></w:p>
    <w:p/>
    <w:p><w:r><w:t>Skills</w:t><w:tab/><w:t>Rust &amp; SQL</w:t><w:br/><w:t>&#x2713; done</w:t></w:r></w:p>
    <w:p><w:r><w:instrText>IGNORED</w:instrText></w:r></w:p>
  </w:body>
</w:document>"#;
        let text = normalise(&docx_xml_text(xml).unwrap());
        assert_eq!(text, "Jane Doe\n\nSkills Rust & SQL\n✓ done");
    }

    #[test]
    fn garbage_is_unreadable_not_a_panic() {
        assert_eq!(
            extract_text(DocFormat::Pdf, b"not a pdf at all"),
            Err(ExtractError::Unreadable("PDF"))
        );
        assert_eq!(
            extract_text(DocFormat::Docx, b"PK\x03\x04 broken"),
            Err(ExtractError::Unreadable("DOCX"))
        );
    }
}
