//! Document text extraction (V0.6.1): PDF, DOCX, and plain text.
//!
//! Pure and read-only: every function takes bytes and returns text or a
//! typed failure. Nothing here writes a file, runs a macro or script, opens
//! an embedded object, follows a link, or treats document text or metadata
//! as an instruction. Callers store the result as a sidecar; the original
//! file bytes are never changed.
//!
//! Limits bound memory and work: input size, PDF pages, DOCX archive
//! entries and inflated size, and extracted text size.

use std::io::Read;

/// Largest document read for extraction (same bound as version history).
pub const MAX_EXTRACT_INPUT_BYTES: u64 = 32 * 1024 * 1024;
/// PDF pages read at most. Later pages are not read (the result says so).
pub const MAX_PDF_PAGES: usize = 500;
/// Extracted text kept at most (UTF-8 bytes). This is also the most Ask
/// reads from a sidecar, so a longer text is cut and marked `truncated`.
pub const MAX_EXTRACTED_TEXT_BYTES: usize = 512 * 1024;
/// DOCX: archive entries scanned, and the inflated `word/document.xml` cap.
pub const MAX_DOCX_ENTRIES: usize = 10_000;
pub const MAX_DOCX_XML_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentKind {
    Pdf,
    Docx,
    Text,
}

impl DocumentKind {
    /// From the file extension only (never from content or metadata).
    pub fn from_name(name: &str) -> Option<Self> {
        let extension = name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase())?;
        match extension.as_str() {
            "pdf" => Some(Self::Pdf),
            "docx" => Some(Self::Docx),
            "txt" | "md" | "markdown" => Some(Self::Text),
            _ => None,
        }
    }

    pub fn extractor(self) -> &'static str {
        match self {
            Self::Pdf => "pdf-v2",
            Self::Docx => "docx-v1",
            Self::Text => "text-v1",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    pub text: String,
    /// Pages (PDF) or paragraphs (DOCX) read; 0 for plain text.
    pub units: usize,
    /// Pages that could not be read (PDF). Their error text is never kept.
    pub failed_units: usize,
    /// The text, or the pages, went past a limit and were cut.
    pub truncated: bool,
}

/// Why no text was produced. `NoText` is a valid document with no text
/// (an image-only PDF, an empty DOCX or file). The others are failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractError {
    NoText,
    TooLarge,
    Encrypted,
    Malformed(&'static str),
}

impl ExtractError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoText => "no_text",
            Self::TooLarge => "too_large",
            Self::Encrypted => "encrypted",
            Self::Malformed(_) => "extraction_failed",
        }
    }

    /// A user-facing message. Never includes parser output or document text.
    pub fn message(&self) -> String {
        match self {
            Self::NoText => "This document has no text to read (it may be scanned or empty).".to_string(),
            Self::TooLarge => format!(
                "This document is too large to extract (over {} MB).",
                MAX_EXTRACT_INPUT_BYTES / (1024 * 1024)
            ),
            Self::Encrypted => "This document is password-protected or encrypted.".to_string(),
            Self::Malformed(what) => format!("This document could not be read: {what}."),
        }
    }
}

pub fn extract(kind: DocumentKind, bytes: &[u8]) -> Result<Extracted, ExtractError> {
    if bytes.len() as u64 > MAX_EXTRACT_INPUT_BYTES {
        return Err(ExtractError::TooLarge);
    }
    match kind {
        DocumentKind::Pdf => extract_pdf(bytes),
        DocumentKind::Docx => extract_docx(bytes),
        DocumentKind::Text => extract_plain(bytes),
    }
}

/// One normalization for every format: no BOM, `\n` line ends, no control
/// characters other than newline and tab, no trailing spaces, at most one
/// blank line in a row, trimmed. Cut at `MAX_EXTRACTED_TEXT_BYTES` on a
/// character boundary.
pub fn normalize(raw: &str) -> (String, bool) {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut out = String::with_capacity(raw.len().min(MAX_EXTRACTED_TEXT_BYTES));
    let mut blank_run = 0usize;
    let mut truncated = false;

    for line in raw.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let cleaned: String = line
            .chars()
            .map(|c| if c == '\t' { c } else if c.is_control() { ' ' } else { c })
            .collect();
        let cleaned = cleaned.trim_end();

        if cleaned.is_empty() {
            blank_run += 1;
            if blank_run > 1 || out.is_empty() {
                continue;
            }
        } else {
            blank_run = 0;
        }

        if out.len() + cleaned.len() + 1 > MAX_EXTRACTED_TEXT_BYTES {
            let room = MAX_EXTRACTED_TEXT_BYTES.saturating_sub(out.len());
            let mut cut = room.min(cleaned.len());
            while cut > 0 && !cleaned.is_char_boundary(cut) {
                cut -= 1;
            }
            out.push_str(&cleaned[..cut]);
            truncated = true;
            break;
        }

        out.push_str(cleaned);
        out.push('\n');
    }

    (out.trim().to_string(), truncated)
}

fn finish(raw: &str, units: usize, failed_units: usize, cut: bool) -> Result<Extracted, ExtractError> {
    let (text, truncated) = normalize(raw);
    if text.is_empty() {
        return Err(ExtractError::NoText);
    }
    Ok(Extracted { text, units, failed_units, truncated: truncated || cut })
}

/// Plain text: UTF-8 (a BOM is allowed). Invalid UTF-8 is a failure, never
/// guessed at, so the index never holds mangled text.
pub fn extract_plain(bytes: &[u8]) -> Result<Extracted, ExtractError> {
    let text = std::str::from_utf8(bytes).map_err(|_| ExtractError::Malformed("it is not UTF-8 text"))?;
    if text.contains('\0') {
        return Err(ExtractError::Malformed("it is not a text file"));
    }
    finish(text, 0, 0, false)
}

fn extract_pdf(bytes: &[u8]) -> Result<Extracted, ExtractError> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(ExtractError::Malformed("it is not a PDF"));
    }

    let document = lopdf::Document::load_mem(bytes).map_err(|_| ExtractError::Malformed("the PDF structure is damaged"))?;

    if document.is_encrypted() {
        return Err(ExtractError::Encrypted);
    }

    let pages = document.get_pages();
    let total = pages.len();
    let mut raw = String::new();
    let mut read = 0usize;
    let mut failed = 0usize;

    for (page_number, _) in pages.into_iter().take(MAX_PDF_PAGES) {
        read += 1;
        match document.extract_text(&[page_number]) {
            Ok(text) => {
                raw.push_str(&text);
                raw.push_str("\n\n");
            }
            // The parser's message is not kept: it is not document text.
            Err(_) => failed += 1,
        }
        if raw.len() > MAX_EXTRACTED_TEXT_BYTES * 2 {
            break;
        }
    }

    if read > 0 && failed == read {
        return Err(ExtractError::Malformed("no page could be read"));
    }

    finish(&raw, read, failed, read < total)
}

/// DOCX is a ZIP archive; only `word/document.xml` is read, and only its
/// text runs (`w:t`), tabs, breaks, and paragraph ends. Macros, embedded
/// objects, images, field codes (`w:instrText`), comments, headers, and
/// document properties are never read or interpreted.
fn extract_docx(bytes: &[u8]) -> Result<Extracted, ExtractError> {
    let xml = zip_entry(bytes, "word/document.xml")?;
    let xml = String::from_utf8(xml).map_err(|_| ExtractError::Malformed("the document text is not UTF-8"))?;
    let (raw, paragraphs) = docx_text(&xml)?;
    finish(&raw, paragraphs, 0, false)
}

fn docx_text(xml: &str) -> Result<(String, usize), ExtractError> {
    use quick_xml::events::Event;

    let mut reader = quick_xml::Reader::from_str(xml);
    let mut out = String::new();
    let mut in_text = false;
    let mut paragraphs = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(element)) => {
                if element.name().as_ref() == "w:t" {
                    in_text = true;
                }
            }
            Ok(Event::Empty(element)) => match element.name().as_ref() {
                "w:tab" => out.push('\t'),
                "w:br" | "w:cr" => out.push('\n'),
                _ => {}
            },
            Ok(Event::End(element)) => match element.name().as_ref() {
                "w:t" => in_text = false,
                "w:p" => {
                    paragraphs += 1;
                    out.push('\n');
                }
                _ => {}
            },
            Ok(Event::Text(text)) if in_text => out.push_str(&text.xml10_content()),
            Ok(Event::GeneralRef(reference)) if in_text => {
                if let Ok(Some(c)) = reference.resolve_char_ref() {
                    out.push(c);
                } else if let Some(value) = quick_xml::escape::resolve_xml_entity(&reference.xml10_content()) {
                    out.push_str(value);
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return Err(ExtractError::Malformed("the document XML is damaged")),
        }
        if out.len() > MAX_EXTRACTED_TEXT_BYTES * 2 {
            break;
        }
    }

    Ok((out, paragraphs))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// One file from a ZIP archive, bounded: the central directory is the only
/// index trusted, every offset is checked, encryption and ZIP64 are
/// refused, and inflation stops at `MAX_DOCX_XML_BYTES` (zip bombs).
fn zip_entry(bytes: &[u8], wanted: &str) -> Result<Vec<u8>, ExtractError> {
    let bad = |what| ExtractError::Malformed(what);
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err(bad("it is not a DOCX file"));
    }

    // End of central directory: in the last 22 + 65535 bytes.
    let search_from = bytes.len().saturating_sub(22 + 65_535);
    let eocd = (search_from..bytes.len().saturating_sub(21))
        .rev()
        .find(|&at| u32_at(bytes, at) == Some(0x0605_4b50))
        .ok_or(bad("the archive index is missing"))?;
    let entries = u16_at(bytes, eocd + 10).ok_or(bad("the archive index is damaged"))? as usize;
    let directory_size = u32_at(bytes, eocd + 12).ok_or(bad("the archive index is damaged"))? as usize;
    let directory = u32_at(bytes, eocd + 16).ok_or(bad("the archive index is damaged"))? as usize;

    if entries > MAX_DOCX_ENTRIES || directory.checked_add(directory_size).is_none_or(|end| end > eocd) {
        return Err(bad("the archive index is damaged"));
    }

    let mut at = directory;
    for _ in 0..entries {
        if u32_at(bytes, at) != Some(0x0201_4b50) {
            return Err(bad("the archive index is damaged"));
        }
        let flags = u16_at(bytes, at + 8).ok_or(bad("the archive index is damaged"))?;
        let method = u16_at(bytes, at + 10).ok_or(bad("the archive index is damaged"))?;
        let compressed = u32_at(bytes, at + 20).ok_or(bad("the archive index is damaged"))?;
        let uncompressed = u32_at(bytes, at + 24).ok_or(bad("the archive index is damaged"))?;
        let name_len = u16_at(bytes, at + 28).ok_or(bad("the archive index is damaged"))? as usize;
        let extra_len = u16_at(bytes, at + 30).ok_or(bad("the archive index is damaged"))? as usize;
        let comment_len = u16_at(bytes, at + 32).ok_or(bad("the archive index is damaged"))? as usize;
        let local = u32_at(bytes, at + 42).ok_or(bad("the archive index is damaged"))? as usize;
        let name = bytes.get(at + 46..at + 46 + name_len).ok_or(bad("the archive index is damaged"))?;
        at += 46 + name_len + extra_len + comment_len;

        if name != wanted.as_bytes() {
            continue;
        }
        if flags & 0x1 != 0 {
            return Err(ExtractError::Encrypted);
        }
        if compressed == u32::MAX || uncompressed == u32::MAX {
            return Err(bad("the archive uses an unsupported format"));
        }
        if uncompressed as usize > MAX_DOCX_XML_BYTES {
            return Err(ExtractError::TooLarge);
        }

        if u32_at(bytes, local) != Some(0x0403_4b50) {
            return Err(bad("the archive entry is damaged"));
        }
        let local_name = u16_at(bytes, local + 26).ok_or(bad("the archive entry is damaged"))? as usize;
        let local_extra = u16_at(bytes, local + 28).ok_or(bad("the archive entry is damaged"))? as usize;
        let start = local + 30 + local_name + local_extra;
        let data = bytes
            .get(start..start.checked_add(compressed as usize).ok_or(bad("the archive entry is damaged"))?)
            .ok_or(bad("the archive entry is damaged"))?;

        return match method {
            0 => Ok(data.to_vec()),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, MAX_DOCX_XML_BYTES).map_err(|error| {
                if matches!(error.status, miniz_oxide::inflate::TINFLStatus::HasMoreOutput) {
                    ExtractError::TooLarge
                } else {
                    bad("the archive entry is damaged")
                }
            }),
            _ => Err(bad("the archive uses an unsupported compression")),
        };
    }

    Err(bad("it has no document body"))
}

/// Read at most `MAX_EXTRACT_INPUT_BYTES + 1` bytes, so an oversized file is
/// refused without loading it.
pub fn read_bounded(mut reader: impl Read) -> Result<Vec<u8>, ExtractError> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(MAX_EXTRACT_INPUT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ExtractError::Malformed("it could not be read"))?;
    if bytes.len() as u64 > MAX_EXTRACT_INPUT_BYTES {
        return Err(ExtractError::TooLarge);
    }
    Ok(bytes)
}

#[cfg(test)]
pub(crate) mod fixtures {
    //! Small, hand-built test documents. Real-world structure, synthetic text.

    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Document, Object, Stream};

    /// A PDF whose pages carry the given lines (one string per page; an
    /// empty string gives a page with no text layer).
    pub fn pdf(pages: &[&str]) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
        });
        let mut kids = Vec::new();
        for text in pages {
            let operations = if text.is_empty() {
                Vec::new()
            } else {
                vec![
                    Operation::new("BT", vec![]),
                    Operation::new("Tf", vec!["F1".into(), 12.into()]),
                    Operation::new("Td", vec![72.into(), 720.into()]),
                    Operation::new("Tj", vec![Object::string_literal(*text)]),
                    Operation::new("ET", vec![]),
                ]
            };
            let content = Content { operations };
            let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
            });
            kids.push(page_id.into());
        }
        let count = kids.len() as i64;
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages", "Kids" => kids, "Count" => count,
                "Resources" => resources_id,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        bytes
    }

    /// A stored-or-deflated ZIP with the given entries (name, bytes).
    pub fn zip(entries: &[(&str, &[u8])], deflate: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut directory = Vec::new();
        for (name, data) in entries {
            let (method, payload): (u16, Vec<u8>) = if deflate {
                (8, miniz_oxide::deflate::compress_to_vec(data, 6))
            } else {
                (0, data.to_vec())
            };
            let offset = out.len() as u32;
            let crc = 0u32; // not checked by the reader (it trusts sizes only)
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&payload);

            directory.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            directory.extend_from_slice(&20u16.to_le_bytes());
            directory.extend_from_slice(&20u16.to_le_bytes());
            directory.extend_from_slice(&0u16.to_le_bytes());
            directory.extend_from_slice(&method.to_le_bytes());
            directory.extend_from_slice(&[0; 4]);
            directory.extend_from_slice(&crc.to_le_bytes());
            directory.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            directory.extend_from_slice(&(data.len() as u32).to_le_bytes());
            directory.extend_from_slice(&(name.len() as u16).to_le_bytes());
            directory.extend_from_slice(&[0; 12]);
            directory.extend_from_slice(&offset.to_le_bytes());
            directory.extend_from_slice(name.as_bytes());
        }
        let directory_offset = out.len() as u32;
        out.extend_from_slice(&directory);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(directory.len() as u32).to_le_bytes());
        out.extend_from_slice(&directory_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    /// A minimal DOCX with one paragraph per string.
    pub fn docx(paragraphs: &[&str]) -> Vec<u8> {
        let body: String = paragraphs
            .iter()
            .map(|p| format!("<w:p><w:r><w:t xml:space=\"preserve\">{p}</w:t></w:r></w:p>"))
            .collect();
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>{body}</w:body></w:document>"
        );
        zip(
            &[
                ("[Content_Types].xml", b"<Types/>"),
                ("word/vbaProject.bin", b"MACRO-PAYLOAD-NEVER-READ"),
                ("word/document.xml", xml.as_bytes()),
            ],
            true,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::{docx, pdf, zip};
    use super::*;

    #[test]
    fn plain_text_and_markdown_are_normalized() {
        let raw = "\u{feff}# Title\r\n\r\n\r\n\r\nLine one   \r\nline\u{0007}two\ttab\n";
        let got = extract_plain(raw.as_bytes()).unwrap();
        assert_eq!(got.text, "# Title\n\nLine one\nline two\ttab");
        assert!(!got.truncated);
        assert_eq!(extract_plain(b"").unwrap_err(), ExtractError::NoText);
        assert_eq!(extract_plain(b"   \n\n  ").unwrap_err(), ExtractError::NoText);
        assert_eq!(extract_plain(&[0xff, 0xfe, 0x41]).unwrap_err().code(), "extraction_failed");
        assert_eq!(extract_plain(b"bin\0ary").unwrap_err().code(), "extraction_failed");
    }

    #[test]
    fn a_normal_pdf_is_extracted_page_by_page() {
        let bytes = pdf(&["Kestrel reference VIOLET-4419", "Second page text"]);
        let got = extract(DocumentKind::Pdf, &bytes).unwrap();
        assert!(got.text.contains("VIOLET-4419") && got.text.contains("Second page text"), "{}", got.text);
        assert_eq!((got.units, got.failed_units, got.truncated), (2, 0, false));
        assert!(!got.text.contains("--- PAGE"), "no synthetic markers in the text");
    }

    #[test]
    fn a_textless_pdf_is_no_text_not_a_failure() {
        let bytes = pdf(&["", ""]);
        assert_eq!(extract(DocumentKind::Pdf, &bytes).unwrap_err(), ExtractError::NoText);
    }

    #[test]
    fn malformed_pdfs_fail_without_parser_output() {
        for bad in [&b"not a pdf"[..], b"%PDF-1.5\ngarbage", b"%PDF-", b""] {
            let err = extract(DocumentKind::Pdf, bad).unwrap_err();
            assert_eq!(err.code(), "extraction_failed", "{bad:?}");
            assert!(!err.message().to_lowercase().contains("lopdf"));
        }
        // A real PDF cut in half.
        let full = pdf(&["Half a document"]);
        let half = &full[..full.len() / 2];
        assert!(extract(DocumentKind::Pdf, half).is_err());
    }

    #[test]
    fn a_normal_docx_reads_only_body_text() {
        let bytes = docx(&["First paragraph &amp; more", "Second &#169; line"]);
        let got = extract(DocumentKind::Docx, &bytes).unwrap();
        assert_eq!(got.text, "First paragraph & more\nSecond \u{a9} line");
        assert_eq!(got.units, 2);
        assert!(!got.text.contains("MACRO"), "macros and other parts are never read");
        // Field codes and properties are not text.
        let xml = "<w:document><w:body><w:p><w:r><w:instrText>HYPERLINK \"http://x\"</w:instrText></w:r><w:r><w:t>Visible</w:t></w:r></w:p></w:body></w:document>";
        let doc = zip(&[("word/document.xml", xml.as_bytes())], false);
        assert_eq!(extract(DocumentKind::Docx, &doc).unwrap().text, "Visible");
    }

    #[test]
    fn malformed_and_hostile_docx_fail_safely() {
        assert_eq!(extract(DocumentKind::Docx, b"not a zip").unwrap_err().code(), "extraction_failed");
        assert_eq!(extract(DocumentKind::Docx, &zip(&[("other.xml", b"<x/>")], true)).unwrap_err().code(), "extraction_failed");
        let full = docx(&["Some text"]);
        assert!(extract(DocumentKind::Docx, &full[..full.len() - 10]).is_err(), "truncated archive");
        let broken = zip(&[("word/document.xml", b"<w:document><w:p><w:t>unclosed")], true);
        // Unclosed XML either fails or yields only the text it could read; never panics.
        let _ = extract(DocumentKind::Docx, &broken);
        assert_eq!(extract(DocumentKind::Docx, &docx(&[])).unwrap_err(), ExtractError::NoText, "empty body");
        // Zip bomb: a small archive that inflates past the limit.
        let huge = vec![b'a'; MAX_DOCX_XML_BYTES + 1];
        let mut bomb = zip(&[("word/document.xml", &huge)], true);
        // Lie about the uncompressed size so only the inflate limit can stop it.
        let at = bomb.windows(4).rposition(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap();
        bomb[at + 24..at + 28].copy_from_slice(&1000u32.to_le_bytes());
        assert!(bomb.len() < 100_000);
        assert_eq!(extract(DocumentKind::Docx, &bomb).unwrap_err(), ExtractError::TooLarge);
        // Encrypted entry flag.
        let mut locked = docx(&["x"]);
        let at = locked.windows(4).rposition(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap();
        locked[at + 8] |= 1;
        assert_eq!(extract(DocumentKind::Docx, &locked).unwrap_err(), ExtractError::Encrypted);
    }

    #[test]
    fn size_limits_are_enforced() {
        let oversized = vec![b'a'; (MAX_EXTRACT_INPUT_BYTES + 1) as usize];
        assert_eq!(extract(DocumentKind::Text, &oversized).unwrap_err(), ExtractError::TooLarge);
        assert_eq!(read_bounded(&oversized[..]).unwrap_err(), ExtractError::TooLarge);
        let long = "word ".repeat(MAX_EXTRACTED_TEXT_BYTES / 2);
        let got = extract_plain(long.as_bytes()).unwrap();
        assert!(got.truncated && got.text.len() <= MAX_EXTRACTED_TEXT_BYTES);
        let wide = "é".repeat(MAX_EXTRACTED_TEXT_BYTES);
        let got = extract_plain(wide.as_bytes()).unwrap();
        assert!(got.truncated && got.text.len() <= MAX_EXTRACTED_TEXT_BYTES, "cut on a char boundary");
    }

    #[test]
    fn kind_comes_from_the_extension_only() {
        assert_eq!(DocumentKind::from_name("a.PDF"), Some(DocumentKind::Pdf));
        assert_eq!(DocumentKind::from_name("a.docx"), Some(DocumentKind::Docx));
        assert_eq!(DocumentKind::from_name("notes.md"), Some(DocumentKind::Text));
        assert_eq!(DocumentKind::from_name("a.docm"), None, "macro-enabled documents are not read");
        assert_eq!(DocumentKind::from_name("noext"), None);
    }
}
