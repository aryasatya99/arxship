//! Executable safety for ARXSHIP's own "Open" (V0.6.1.2 phase 5).
//!
//! ARXSHIP opens a file by handing it to macOS (`/usr/bin/open`), which picks
//! the default app from the file's type, mostly its extension. Some types are
//! run rather than shown (`.command`, extensionless executables, `.terminal`,
//! installers, scripts, URL and file links). So ARXSHIP hands over only files
//! it can classify as ordinary documents or media, and refuses everything
//! else without launching it:
//! - a regular file (folders, including `.app` bundles, are navigated by the
//!   caller and never launched);
//! - whose resolved target's extension is on the allowlist below (the target,
//!   not a link's name, so `report.pdf` linking to `run.command` is refused);
//! - and whose first bytes are not an executable signature, so a program
//!   renamed to `.pdf` is refused too.
//!
//! An unknown type, no extension, or a file that cannot be read is refused:
//! the policy fails closed. This governs ARXSHIP only; it is not a sandbox,
//! and macOS Finder, Terminal, or other apps can still open these files.

use std::io::Read;
use std::path::Path;

use crate::storage::StorageError;

/// What ARXSHIP may hand to macOS to open. Kept short on purpose: formats
/// with macros (`.docm`, legacy `.doc`/`.xls`/`.ppt`, OpenDocument), active
/// web content (`.html`, `.svg`), archives and disk images, and links are
/// not on it.
pub const LAUNCHABLE_EXTENSIONS: &[&str] = &[
    // Documents
    "pdf", "txt", "text", "md", "markdown", "rtf", "csv", "tsv", "json", "log",
    // Office Open XML without macros, and iWork
    "docx", "xlsx", "pptx", "pages", "numbers", "key",
    // Images
    "png", "jpg", "jpeg", "gif", "heic", "heif", "webp", "tif", "tiff", "bmp",
    // Audio and video
    "mp3", "m4a", "wav", "aac", "mp4", "mov", "m4v",
];

/// One message for every refusal: it names no path, type, or reason.
pub const NOT_LAUNCHABLE: &str =
    "ARXSHIP does not open this kind of file. Open it from Finder if you trust it.";

/// Leading bytes of programs: Mach-O (32/64-bit, both byte orders),
/// universal (fat) binaries and Java classes, ELF, Windows PE, and scripts.
const EXECUTABLE_SIGNATURES: &[&[u8]] = &[
    &[0xfe, 0xed, 0xfa, 0xce],
    &[0xfe, 0xed, 0xfa, 0xcf],
    &[0xce, 0xfa, 0xed, 0xfe],
    &[0xcf, 0xfa, 0xed, 0xfe],
    &[0xca, 0xfe, 0xba, 0xbe],
    &[0x7f, b'E', b'L', b'F'],
    b"MZ",
    b"#!",
];

fn refused() -> StorageError {
    StorageError::unsupported(NOT_LAUNCHABLE)
}

/// `Ok` only for a regular, allowlisted, non-program file at `canonical`
/// (an already resolved path). Reads at most 4 bytes; never launches.
pub fn check_launchable(canonical: &Path) -> Result<(), StorageError> {
    let metadata = std::fs::symlink_metadata(canonical).map_err(|_| refused())?;
    if !metadata.file_type().is_file() {
        return Err(refused());
    }

    let extension = canonical
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .ok_or_else(refused)?;
    if !LAUNCHABLE_EXTENSIONS.contains(&extension.as_str()) {
        return Err(refused());
    }

    let mut head = Vec::with_capacity(4);
    std::fs::File::open(canonical)
        .and_then(|file| file.take(4).read_to_end(&mut head))
        .map_err(|_| refused())?;
    if EXECUTABLE_SIGNATURES.iter().any(|signature| head.starts_with(signature)) {
        return Err(refused());
    }

    Ok(())
}

/// Never opened from ARXSHIP, even by an explicit "Open With…": types that
/// run, install, or point elsewhere when opened.
pub const NEVER_OPEN_WITH: &[&str] = &[
    "app", "command", "tool", "terminal", "pkg", "mpkg", "workflow", "action", "scpt", "scptd",
    "applescript", "jar", "webloc", "inetloc", "fileloc", "url", "prefpane", "kext", "plugin",
    "bundle", "mobileconfig", "xpc", "dmg", "osax", "service",
];

/// Apps that run what they open (a script in Terminal runs). "Open With…"
/// never offers or uses them.
pub const RUNNER_APPS: &[&str] = &[
    "com.apple.Terminal",
    "com.googlecode.iterm2",
    "dev.warp.Warp-Stable",
    "com.apple.ScriptEditor2",
    "com.apple.Automator",
    "org.python.PythonLauncher",
    "com.apple.installer",
    "com.apple.JavaLauncher",
];

pub const NOT_OPENABLE_WITH: &str =
    "ARXSHIP does not open this item in that app. Open it from Finder if you trust it.";

/// Programs: Mach-O (all forms), ELF, Windows PE. Unlike plain Open, a
/// script ("#!") may be opened by an explicit choice, in an editor.
const BINARY_SIGNATURES: &[&[u8]] = &[
    &[0xfe, 0xed, 0xfa, 0xce],
    &[0xfe, 0xed, 0xfa, 0xcf],
    &[0xce, 0xfa, 0xed, 0xfe],
    &[0xcf, 0xfa, 0xed, 0xfe],
    &[0xca, 0xfe, 0xba, 0xbe],
    &[0x7f, b'E', b'L', b'F'],
    b"MZ",
];

/// The rule for an explicit "Open With…": professional and code files may
/// go to an app the person chose (and LaunchServices lists for them);
/// programs, installers, links, and runner apps never.
pub fn check_open_with(canonical: &Path, bundle_id: &str) -> Result<(), StorageError> {
    let refused = || StorageError::unsupported(NOT_OPENABLE_WITH);
    if RUNNER_APPS.contains(&bundle_id) {
        return Err(refused());
    }
    let metadata = std::fs::symlink_metadata(canonical).map_err(|_| refused())?;
    let extension = canonical
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .unwrap_or_default();
    if NEVER_OPEN_WITH.contains(&extension.as_str()) {
        return Err(refused());
    }
    if metadata.file_type().is_dir() {
        return Ok(());
    }
    if !metadata.file_type().is_file() {
        return Err(refused());
    }
    let mut head = Vec::with_capacity(4);
    std::fs::File::open(canonical)
        .and_then(|file| file.take(4).read_to_end(&mut head))
        .map_err(|_| refused())?;
    if BINARY_SIGNATURES.iter().any(|signature| head.starts_with(signature)) {
        return Err(refused());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn scratch() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "arxship-open-policy-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn verdict(path: &Path) -> &'static str {
        match check_launchable(path) {
            Ok(()) => "open",
            Err(err) => {
                assert_eq!((err.code, err.message.as_str()), ("unsupported", NOT_LAUNCHABLE));
                "refused"
            }
        }
    }

    #[test]
    fn open_with_takes_professional_and_code_files_but_never_programs_or_runners() {
        let dir = scratch();
        for (name, bytes) in [
            ("plan.dwg", &b"AC1032"[..]),
            ("model.f3d", b"PK\x03\x04"),
            ("art.psd", b"8BPS"),
            ("logo.ai", b"%PDF-1.5"),
            ("cut.prproj", b"\x1f\x8b"),
            ("scene.blend", b"BLENDER"),
            ("main.rs", b"fn main() {}"),
            ("deploy.sh", b"#!/bin/sh\necho hi"),
        ] {
            fs::write(dir.join(name), bytes).unwrap();
            assert!(check_open_with(&dir.join(name), "com.example.Editor").is_ok(), "{name}");
            // Plain Open still refuses all but documents and media.
            assert_eq!(verdict(&dir.join(name)), "refused", "{name}");
        }
        // A script never goes to an app that runs it.
        for runner in RUNNER_APPS {
            assert!(check_open_with(&dir.join("deploy.sh"), runner).is_err(), "{runner}");
        }
        // Programs, installers and links are refused whatever the app.
        fs::write(dir.join("tool.bin"), [0xcf, 0xfa, 0xed, 0xfe, 7]).unwrap();
        fs::write(dir.join("setup.exe"), b"MZ\x90\x00").unwrap();
        for name in ["run.command", "install.pkg", "go.webloc", "x.workflow"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        for name in ["tool.bin", "setup.exe", "run.command", "install.pkg", "go.webloc", "x.workflow"] {
            let err = check_open_with(&dir.join(name), "com.example.Editor").unwrap_err();
            assert_eq!((err.code, err.message.as_str()), ("unsupported", NOT_OPENABLE_WITH), "{name}");
        }
        // A folder may open as a project; an app bundle never.
        fs::create_dir(dir.join("Project")).unwrap();
        fs::create_dir(dir.join("Tool.app")).unwrap();
        assert!(check_open_with(&dir.join("Project"), "com.microsoft.VSCode").is_ok());
        assert!(check_open_with(&dir.join("Tool.app"), "com.microsoft.VSCode").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ordinary_documents_and_media_may_be_opened() {
        let dir = scratch();
        for (name, bytes) in [
            ("report.pdf", &b"%PDF-1.7\n"[..]),
            ("notes.TXT", b"plain text"),
            ("readme.md", b"# heading"),
            ("table.csv", b"a,b\n1,2"),
            ("letter.docx", b"PK\x03\x04rest"),
            ("deck.key", b"PK\x03\x04rest"),
            ("photo.jpeg", b"\xff\xd8\xff\xe0"),
            ("clip.mov", b"\x00\x00\x00\x14ftyp"),
            ("empty.txt", b""),
            ("plan.command.pdf", b"%PDF-1.4"),
        ] {
            fs::write(dir.join(name), bytes).unwrap();
            assert_eq!(verdict(&dir.join(name)), "open", "{name}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn programs_scripts_installers_links_and_unknown_types_are_refused() {
        let dir = scratch();
        for name in [
            "run.command", "setup.sh", "tool.zsh", "task.tool", "session.terminal", "flow.workflow",
            "script.scpt", "script.applescript", "app.jar", "installer.pkg", "installer.mpkg",
            "image.dmg", "bundle.zip", "page.html", "page.htm", "drawing.svg", "data.xml",
            "site.webloc", "site.inetloc", "file.fileloc", "site.url", "macro.docm", "macro.xlsm",
            "macro.pptm", "legacy.doc", "legacy.xls", "legacy.ppt", "open.odt", "code.py",
            "code.js", "code.rb", "pane.prefPane", "binary", ".pdf", "trailing.pdf.", "spaced.pdf ",
            "lookalike.pdf\u{200b}", "cyrillic.р\u{0434}f", "run.pdf.command",
        ] {
            fs::write(dir.join(name), b"harmless test bytes").unwrap();
            assert_eq!(verdict(&dir.join(name)), "refused", "{name:?}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn programs_renamed_as_documents_are_refused_by_their_signature() {
        let dir = scratch();
        for (name, bytes) in [
            ("macho64.pdf", &[0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1][..]),
            ("macho32.txt", &[0xce, 0xfa, 0xed, 0xfe, 7, 0, 0, 0]),
            ("machobe.png", &[0xfe, 0xed, 0xfa, 0xcf]),
            ("machobe32.jpg", &[0xfe, 0xed, 0xfa, 0xce]),
            ("universal.docx", &[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 2]),
            ("elf.md", &[0x7f, b'E', b'L', b'F', 2, 1, 1]),
            ("pe.csv", b"MZ\x90\x00"),
            ("script.txt", b"#!/bin/sh\necho hi\n"),
        ] {
            fs::write(dir.join(name), bytes).unwrap();
            assert_eq!(verdict(&dir.join(name)), "refused", "{name}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_regular_files_are_judged_by_their_real_target() {
        let dir = scratch();
        fs::write(dir.join("doc.pdf"), b"%PDF").unwrap();
        fs::write(dir.join("run.command"), b"true").unwrap();
        fs::create_dir(dir.join("Viewer.app")).unwrap();
        fs::create_dir(dir.join("folder.pdf")).unwrap();
        // A link is refused as such; callers pass the resolved target.
        symlink(dir.join("run.command"), dir.join("innocent.pdf")).unwrap();
        symlink(dir.join("doc.pdf"), dir.join("alias.pdf")).unwrap();
        assert_eq!(verdict(&dir.join("innocent.pdf")), "refused");
        assert_eq!(verdict(&dir.join("alias.pdf")), "refused");
        assert_eq!(verdict(&fs::canonicalize(dir.join("innocent.pdf")).unwrap()), "refused", "target is a .command");
        assert_eq!(verdict(&fs::canonicalize(dir.join("alias.pdf")).unwrap()), "open", "target is a PDF");
        // Folders, bundles, missing and unreadable files are refused.
        assert_eq!(verdict(&dir.join("Viewer.app")), "refused");
        assert_eq!(verdict(&dir.join("folder.pdf")), "refused");
        assert_eq!(verdict(&dir.join("missing.pdf")), "refused");
        fs::write(dir.join("locked.pdf"), b"%PDF").unwrap();
        fs::set_permissions(dir.join("locked.pdf"), fs::Permissions::from_mode(0o000)).unwrap();
        let locked = verdict(&dir.join("locked.pdf"));
        fs::set_permissions(dir.join("locked.pdf"), fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(locked, "refused", "unreadable fails closed");
        let _ = fs::remove_dir_all(&dir);
    }
}
