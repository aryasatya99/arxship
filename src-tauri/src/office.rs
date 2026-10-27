//! Office files a model drafted (F4): checked here before they can be
//! proposed. The API builds .xlsx/.docx/.pptx from a validated spec; Rust
//! does not trust that and checks the package itself: size, a real OOXML
//! package (a ZIP with `[Content_Types].xml`), and no macros, ActiveX,
//! embedded objects, or links to other workbooks. A checked file is staged
//! in the vault (`metadata/office-staging/<sha256>`); an agent proposal
//! names it by hash, so the bytes never travel in the proposal record.

use crate::storage::StorageError;

pub const MAX_OFFICE_BYTES: usize = 10 * 1024 * 1024;
pub const OFFICE_EXTENSIONS: &[&str] = &["xlsx", "docx", "pptx"];
const MAX_ENTRIES: usize = 4000;

/// Parts that carry code or reach outside the file.
const FORBIDDEN_PARTS: &[&str] = &["vbaproject", "activex", "externallink", "oleobject", "/embeddings/", "vbadata"];

pub fn refused(reason: &str) -> StorageError {
    StorageError::unsupported(format!("This Office file cannot be proposed: {reason}."))
}

pub fn office_extension(path: &str) -> Option<&'static str> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    OFFICE_EXTENSIONS.iter().copied().find(|known| *known == extension)
}

pub fn base64_decode(text: &str) -> Result<Vec<u8>, StorageError> {
    fn value(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some(u32::from(byte - b'A')),
            b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes = text.trim().as_bytes();
    if bytes.len() % 4 != 0 || bytes.len() / 4 * 3 > MAX_OFFICE_BYTES + 3 {
        return Err(refused("it is not valid base64 or it is larger than 10 MB"));
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let last = index == bytes.len() / 4 - 1;
        let pad = chunk.iter().rev().take_while(|byte| **byte == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return Err(refused("it is not valid base64"));
        }
        let mut n = 0u32;
        for (position, byte) in chunk.iter().enumerate() {
            let digit = if position >= 4 - pad { 0 } else { value(*byte).ok_or_else(|| refused("it is not valid base64"))? };
            n = (n << 6) | digit;
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Ok(out)
}

/// Entry names of a ZIP file, read from its central directory.
pub fn zip_entry_names(bytes: &[u8]) -> Result<Vec<String>, StorageError> {
    let not_zip = || refused("it is not an Office package");
    if !bytes.starts_with(b"PK\x03\x04") || bytes.len() < 22 {
        return Err(not_zip());
    }
    // End of central directory: signature, then counts and the directory offset.
    let search_from = bytes.len().saturating_sub(22 + 65_535);
    let eocd = (search_from..=bytes.len() - 22)
        .rev()
        .find(|&at| bytes[at..at + 4] == *b"PK\x05\x06")
        .ok_or_else(not_zip)?;
    let read_u16 = |at: usize| -> Option<usize> { bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize) };
    let read_u32 = |at: usize| -> Option<usize> {
        bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let count = read_u16(eocd + 10).ok_or_else(not_zip)?;
    let mut at = read_u32(eocd + 16).ok_or_else(not_zip)?;
    if count > MAX_ENTRIES {
        return Err(refused("it has too many parts"));
    }
    let mut names = Vec::with_capacity(count);
    for _ in 0..count {
        if bytes.get(at..at + 4) != Some(b"PK\x01\x02") {
            return Err(not_zip());
        }
        let name_len = read_u16(at + 28).ok_or_else(not_zip)?;
        let extra_len = read_u16(at + 30).ok_or_else(not_zip)?;
        let comment_len = read_u16(at + 32).ok_or_else(not_zip)?;
        let name = bytes.get(at + 46..at + 46 + name_len).ok_or_else(not_zip)?;
        names.push(String::from_utf8_lossy(name).into_owned());
        at += 46 + name_len + extra_len + comment_len;
    }
    Ok(names)
}

/// The checks every proposed Office file passes.
pub fn check_package(bytes: &[u8], extension: &str) -> Result<(), StorageError> {
    if bytes.len() > MAX_OFFICE_BYTES {
        return Err(refused("it is larger than 10 MB"));
    }
    let names = zip_entry_names(bytes)?;
    if !names.iter().any(|name| name == "[Content_Types].xml") {
        return Err(refused("it is not an Office package"));
    }
    let main = match extension {
        "xlsx" => "xl/",
        "docx" => "word/",
        "pptx" => "ppt/",
        _ => return Err(refused("only .xlsx, .docx and .pptx files can be proposed")),
    };
    if !names.iter().any(|name| name.starts_with(main)) {
        return Err(refused("its contents do not match its type"));
    }
    for name in &names {
        let lowered = name.to_ascii_lowercase();
        if name.starts_with('/') || name.contains("..") || name.contains('\\') {
            return Err(refused("a part has an unsafe name"));
        }
        if FORBIDDEN_PARTS.iter().any(|part| lowered.contains(part))
            || (lowered.ends_with(".bin") && !lowered.contains("printersettings"))
        {
            return Err(refused("it contains macros, embedded objects or external links"));
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A ZIP with stored (uncompressed) entries, enough for the checks.
    pub(crate) fn zip_with(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in entries {
            let offset = out.len() as u32;
            let mut local = Vec::new();
            local.extend_from_slice(b"PK\x03\x04");
            local.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            local.extend_from_slice(&0u32.to_le_bytes());
            local.extend_from_slice(&(data.len() as u32).to_le_bytes());
            local.extend_from_slice(&(data.len() as u32).to_le_bytes());
            local.extend_from_slice(&(name.len() as u16).to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(name.as_bytes());
            local.extend_from_slice(data);
            out.extend_from_slice(&local);
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            // Extra and comment lengths, disk, internal and external attributes.
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let directory_at = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&directory_at.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    pub(crate) fn workbook() -> Vec<u8> {
        zip_with(&[("[Content_Types].xml", b"<Types/>"), ("xl/workbook.xml", b"<workbook/>"), ("xl/worksheets/sheet1.xml", b"<x/>")])
    }

    #[test]
    fn base64_round_trips_and_refuses_garbage() {
        assert_eq!(base64_decode("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(base64_decode("Zm8=").unwrap(), b"fo");
        assert_eq!(base64_decode(&crate::apps::base64(&workbook())).unwrap(), workbook());
        for bad in ["Zm9", "Zm=v", "@@@@", "Zg==Zg=="] {
            assert!(base64_decode(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_clean_office_packages_pass() {
        assert!(check_package(&workbook(), "xlsx").is_ok());
        assert_eq!(zip_entry_names(&workbook()).unwrap().len(), 3);
        let refusals = [
            (zip_with(&[("[Content_Types].xml", b"x"), ("xl/workbook.xml", b"x"), ("xl/vbaProject.bin", b"x")]), "xlsx"),
            (zip_with(&[("[Content_Types].xml", b"x"), ("xl/workbook.xml", b"x"), ("xl/externalLinks/externalLink1.xml", b"x")]), "xlsx"),
            (zip_with(&[("[Content_Types].xml", b"x"), ("word/document.xml", b"x"), ("word/embeddings/oleObject1.bin", b"x")]), "docx"),
            (zip_with(&[("[Content_Types].xml", b"x"), ("ppt/presentation.xml", b"x"), ("ppt/activeX/activeX1.xml", b"x")]), "pptx"),
            (zip_with(&[("xl/workbook.xml", b"x")]), "xlsx"),
            (zip_with(&[("[Content_Types].xml", b"x"), ("word/document.xml", b"x")]), "xlsx"),
            (zip_with(&[("[Content_Types].xml", b"x"), ("xl/../../evil", b"x")]), "xlsx"),
            (workbook(), "xlsm"),
            (b"not a zip at all, just text".to_vec(), "xlsx"),
            (vec![0u8; MAX_OFFICE_BYTES + 1], "xlsx"),
        ];
        for (bytes, extension) in refusals {
            let err = check_package(&bytes, extension).unwrap_err();
            assert_eq!(err.code, "unsupported", "{}", err.message);
        }
        assert_eq!(office_extension("Budget/plan.XLSX"), Some("xlsx"));
        assert_eq!(office_extension("notes.txt"), None);
    }
}
