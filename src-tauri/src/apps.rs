//! "Open With…" (F2-M3): the apps macOS LaunchServices lists for an item,
//! the default first, with their icons; and opening an item in one of them
//! through NSWorkspace. No shell, no `/usr/bin/open`: an item's name never
//! becomes part of a command.

use std::path::{Path, PathBuf};

use crate::storage::StorageError;

/// Most apps offered for one item (the default always among them).
pub const MAX_APPS: usize = 16;

/// An app as the window sees it: no host path.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AppChoice {
    pub name: String,
    pub bundle_id: String,
    pub is_default: bool,
    /// PNG, base64; "" when macOS gave no icon.
    pub icon_png_base64: String,
    /// A known AI or cloud app: the window warns that it may upload the
    /// file to an online service before opening it there.
    pub uploads_online: bool,
}

/// AI assistants and cloud editors that may send what they open to their
/// service. Opening there is allowed, after a warning.
pub const ONLINE_APPS: &[&str] = &[
    "com.openai.chat",
    "com.openai.codex",
    "com.anthropic.claudefordesktop",
    "com.moonshot.kimichat",
    "com.kimi.code.desktop",
    "ai.perplexity.mac",
    "com.canva.canvaeditor",
    "notion.id",
];

pub fn uploads_online_in(bundle_id: &str, online: &[&str]) -> bool {
    online.contains(&bundle_id)
}

pub fn uploads_online(bundle_id: &str) -> bool {
    uploads_online_in(bundle_id, ONLINE_APPS)
}

/// An app as Rust uses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub name: String,
    pub bundle_id: String,
    pub app_path: PathBuf,
    pub is_default: bool,
}

/// LaunchServices, or a stand-in in tests.
pub trait AppCatalog {
    /// Apps that can open `target`, default first.
    fn apps_for(&self, target: &Path) -> Vec<AppEntry>;
    fn icon_png(&self, app_path: &Path) -> Option<Vec<u8>>;
    /// The installed app with this bundle id, if any.
    fn app_for_bundle(&self, bundle_id: &str) -> Option<AppEntry>;
    /// Open `target` in the app at `app_path`.
    fn open(&self, target: &Path, app_path: &Path) -> Result<(), StorageError>;
}

/// The apps offered: runners left out, one entry per bundle id, the
/// default first and the rest by name, at most MAX_APPS.
pub fn offered(mut apps: Vec<AppEntry>) -> Vec<AppEntry> {
    apps.retain(|app| !app.bundle_id.is_empty() && !crate::open_policy::RUNNER_APPS.contains(&app.bundle_id.as_str()));
    apps.sort_by(|left, right| {
        right
            .is_default
            .cmp(&left.is_default)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    let mut seen = Vec::<String>::new();
    apps.retain(|app| {
        if seen.contains(&app.bundle_id) {
            return false;
        }
        seen.push(app.bundle_id.clone());
        true
    });
    apps.truncate(MAX_APPS);
    apps
}

pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { ALPHABET[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHABET[n as usize & 63] as char } else { '=' });
    }
    out
}

/// macOS LaunchServices through NSWorkspace.
pub struct SystemApps;

/// The system share sheet (F2-M4), or a stand-in in tests.
pub trait SharePresenter {
    /// Show the picker for one file. Nothing is sent until the person picks
    /// a service and confirms it there.
    fn present(&self, file: &Path) -> Result<(), StorageError>;
}

/// NSSharingServicePicker over the app window.
pub struct WindowShare(pub tauri::WebviewWindow);

#[cfg(target_os = "macos")]
thread_local! {
    /// The picker on screen, kept alive while it shows (main thread only).
    static PICKER: std::cell::RefCell<Option<objc2::rc::Retained<objc2_app_kit::NSSharingServicePicker>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(target_os = "macos")]
impl SharePresenter for WindowShare {
    fn present(&self, file: &Path) -> Result<(), StorageError> {
        use objc2::rc::Retained;
        use objc2::AnyThread;
        use objc2_app_kit::{NSSharingServicePicker, NSView};
        use objc2_foundation::{NSArray, NSPoint, NSRect, NSRectEdge, NSSize, NSString, NSURL};

        let failed = || StorageError::io("Failed to show the share sheet");
        let view = self.0.ns_view().map_err(|_| failed())? as usize;
        let path = file.to_str().ok_or_else(failed)?.to_string();
        self.0
            .run_on_main_thread(move || {
                // SAFETY: Tauri's window view, used on the main thread while the window lives.
                let Some(view) = (unsafe { (view as *mut NSView).as_ref() }) else { return };
                let url: Retained<NSURL> = NSURL::fileURLWithPath(&NSString::from_str(&path));
                let item: Retained<objc2::runtime::AnyObject> = url.into();
                let items = NSArray::from_retained_slice(&[item]);
                let picker = unsafe { NSSharingServicePicker::initWithItems(NSSharingServicePicker::alloc(), &items) };
                let bounds = view.bounds();
                let top = if view.isFlipped() { 56.0 } else { bounds.size.height - 56.0 };
                let anchor = NSRect::new(NSPoint::new(bounds.size.width / 2.0, top), NSSize::new(1.0, 1.0));
                picker.showRelativeToRect_ofView_preferredEdge(anchor, view, NSRectEdge::MinY);
                PICKER.with(|slot| *slot.borrow_mut() = Some(picker));
            })
            .map_err(|_| failed())
    }
}

#[cfg(not(target_os = "macos"))]
impl SharePresenter for WindowShare {
    fn present(&self, _file: &Path) -> Result<(), StorageError> {
        Err(StorageError::unsupported("Share is available on macOS"))
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2::rc::Retained;
    use objc2::AnyThread;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSWorkspace, NSWorkspaceOpenConfiguration};
    use objc2_foundation::{NSArray, NSBundle, NSDictionary, NSFileManager, NSPoint, NSRect, NSSize, NSString, NSURL};

    fn file_url(path: &Path) -> Option<Retained<NSURL>> {
        let path = path.to_str()?;
        Some(NSURL::fileURLWithPath(&NSString::from_str(path)))
    }

    fn url_path(url: &NSURL) -> Option<PathBuf> {
        url.path().map(|path| PathBuf::from(path.to_string()))
    }

    fn entry(url: &NSURL, is_default: bool) -> Option<AppEntry> {
        let app_path = url_path(url)?;
        let bundle = NSBundle::bundleWithURL(url)?;
        let bundle_id = bundle.bundleIdentifier()?.to_string();
        let name = NSFileManager::defaultManager()
            .displayNameAtPath(&NSString::from_str(app_path.to_str()?))
            .to_string();
        let name = name.strip_suffix(".app").unwrap_or(&name).to_string();
        Some(AppEntry { name, bundle_id, app_path, is_default })
    }

    impl AppCatalog for SystemApps {
        fn apps_for(&self, target: &Path) -> Vec<AppEntry> {
            let Some(url) = file_url(target) else { return Vec::new() };
            let workspace = NSWorkspace::sharedWorkspace();
            let default = workspace.URLForApplicationToOpenURL(&url).and_then(|app| entry(&app, true));
            let mut apps: Vec<AppEntry> = default.into_iter().collect();
            for app in workspace.URLsForApplicationsToOpenURL(&url).iter() {
                if let Some(app) = entry(&app, false) {
                    apps.push(app);
                }
            }
            offered(apps)
        }

        fn app_for_bundle(&self, bundle_id: &str) -> Option<AppEntry> {
            if bundle_id.is_empty() {
                return None;
            }
            let workspace = NSWorkspace::sharedWorkspace();
            let url = workspace.URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))?;
            entry(&url, false)
        }

        fn icon_png(&self, app_path: &Path) -> Option<Vec<u8>> {
            let workspace = NSWorkspace::sharedWorkspace();
            let image = workspace.iconForFile(&NSString::from_str(app_path.to_str()?));
            let mut rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(32.0, 32.0));
            let cg = unsafe { image.CGImageForProposedRect_context_hints(&mut rect, None, None) }?;
            let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &cg);
            let data = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
            Some(data.to_vec())
        }

        fn open(&self, target: &Path, app_path: &Path) -> Result<(), StorageError> {
            let failed = || StorageError::io("Failed to open in that app");
            let (Some(item), Some(app)) = (file_url(target), file_url(app_path)) else {
                return Err(failed());
            };
            let workspace = NSWorkspace::sharedWorkspace();
            let configuration = NSWorkspaceOpenConfiguration::configuration();
            workspace.openURLs_withApplicationAtURL_configuration_completionHandler(
                &NSArray::from_retained_slice(&[item]),
                &app,
                &configuration,
                None,
            );
            Ok(())
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl AppCatalog for SystemApps {
    fn apps_for(&self, _target: &Path) -> Vec<AppEntry> {
        Vec::new()
    }

    fn icon_png(&self, _app_path: &Path) -> Option<Vec<u8>> {
        None
    }

    fn app_for_bundle(&self, _bundle_id: &str) -> Option<AppEntry> {
        None
    }

    fn open(&self, _target: &Path, _app_path: &Path) -> Result<(), StorageError> {
        Err(StorageError::unsupported("Open With is available on macOS"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, bundle_id: &str, is_default: bool) -> AppEntry {
        AppEntry { name: name.to_string(), bundle_id: bundle_id.to_string(), app_path: PathBuf::from(format!("/Applications/{name}.app")), is_default }
    }

    #[test]
    fn the_default_comes_first_runners_and_repeats_are_left_out() {
        let offered = offered(vec![
            app("Xcode", "com.apple.dt.Xcode", false),
            app("Terminal", "com.apple.Terminal", false),
            app("TextEdit", "com.apple.TextEdit", false),
            app("Visual Studio Code", "com.microsoft.VSCode", true),
            app("textedit copy", "com.apple.TextEdit", false),
            app("Nameless", "", false),
        ]);
        let ids: Vec<&str> = offered.iter().map(|app| app.bundle_id.as_str()).collect();
        assert_eq!(ids, ["com.microsoft.VSCode", "com.apple.TextEdit", "com.apple.dt.Xcode"]);
        let many = (0..40).map(|index| app(&format!("App {index:02}"), &format!("com.example.{index}"), false)).collect();
        assert_eq!(super::offered(many).len(), MAX_APPS);
    }

    #[test]
    fn apps_that_may_upload_the_file_online_are_marked() {
        let online = ["com.example.cloudai", "com.example.notes"];
        assert!(uploads_online_in("com.example.cloudai", &online));
        assert!(!uploads_online_in("com.apple.TextEdit", &online));
        // The real list holds the AI and cloud apps known on this Mac.
        for bundle in ["com.openai.chat", "com.openai.codex", "com.anthropic.claudefordesktop", "com.moonshot.kimichat", "com.kimi.code.desktop"] {
            assert!(uploads_online(bundle), "{bundle}");
        }
        assert!(!uploads_online("com.microsoft.Word"));
    }

    #[test]
    fn base64_matches_the_standard_encoding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(&[0x89, b'P', b'N', b'G', 0xff]), "iVBOR/8=");
    }

    /// The real LaunchServices: a text file is offered TextEdit and has a
    /// default app with an icon. Nothing is opened.
    #[cfg(target_os = "macos")]
    #[test]
    fn launch_services_lists_apps_for_a_text_file() {
        let dir = std::env::temp_dir().join(format!("arxship-apps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("note.txt");
        std::fs::write(&file, b"hello").unwrap();
        let apps = SystemApps.apps_for(&file);
        assert!(apps.iter().any(|app| app.bundle_id == "com.apple.TextEdit"), "{apps:?}");
        assert!(apps[0].is_default, "default first: {apps:?}");
        assert!(apps.iter().all(|app| !crate::open_policy::RUNNER_APPS.contains(&app.bundle_id.as_str())));
        let icon = SystemApps.icon_png(&apps[0].app_path).expect("an icon");
        assert!(icon.starts_with(&[0x89, b'P', b'N', b'G']));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
