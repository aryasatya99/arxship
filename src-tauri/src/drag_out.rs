//! B2: dragging a file out of ARXSHIP into Finder, Mail, VS Code, TextEdit…
//!
//! The window's own drag (pointer events) moves items inside ARXSHIP. When
//! that drag leaves the window, Rust prepares the file (a version first; a
//! version itself becomes a read-only copy, see `DriveService::prepare_drag_out`)
//! and starts a native AppKit drag session for it. The session offers only
//! the Copy operation and ignores modifier keys: Finder copies (never moves)
//! the file, and the Dock's Trash refuses it (it needs Delete). While the
//! drag is under way, a drop of that same file back on ARXSHIP's window is
//! not treated as an import.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// NSDragOperationCopy: the only operation a drag out offers.
const COPY: usize = 1;

/// The file being dragged out, while its session runs.
static ACTIVE: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn allowed_operation_bits() -> usize {
    COPY
}

pub fn begin_tracking(path: &Path) {
    *ACTIVE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(path.to_path_buf());
}

pub fn end_tracking() {
    *ACTIVE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// Whether a drop on ARXSHIP's own window is the file it is dragging out.
pub fn is_own_drag(paths: &[PathBuf]) -> bool {
    let active = ACTIVE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    matches!((active.as_ref(), paths), (Some(active), [only]) if only == active)
}

#[cfg(target_os = "macos")]
mod native {
    use super::{allowed_operation_bits, end_tracking};
    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, AnyThread, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession, NSDraggingSource,
        NSEvent, NSEventModifierFlags, NSEventType, NSPasteboardWriting, NSView, NSWorkspace,
    };
    use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString, NSURL};

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "ArxshipDragOutSource"]
        pub struct DragOutSource;

        unsafe impl NSObjectProtocol for DragOutSource {}

        unsafe impl NSDraggingSource for DragOutSource {
            #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
            fn operation_mask(&self, _session: &NSDraggingSession, _context: NSDraggingContext) -> NSDragOperation {
                NSDragOperation(allowed_operation_bits())
            }

            #[unsafe(method(ignoreModifierKeysForDraggingSession:))]
            fn ignore_modifier_keys(&self, _session: &NSDraggingSession) -> bool {
                true
            }

            #[unsafe(method(draggingSession:endedAtPoint:operation:))]
            fn ended(&self, _session: &NSDraggingSession, _point: NSPoint, _operation: NSDragOperation) {
                end_tracking();
                SOURCE.with(|slot| slot.borrow_mut().take());
            }
        }
    );

    thread_local! {
        /// The source of the drag on screen, kept alive until it ends.
        static SOURCE: std::cell::RefCell<Option<Retained<DragOutSource>>> = const { std::cell::RefCell::new(None) };
    }

    /// Start the drag on the main thread, at the mouse, with the file's icon.
    pub fn begin(view: &NSView, path: &str) -> bool {
        let Some(mtm) = MainThreadMarker::new() else { return false };
        let source: Retained<DragOutSource> = unsafe { msg_send![DragOutSource::alloc(mtm), init] };
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        let writer: Retained<ProtocolObject<dyn NSPasteboardWriting>> = ProtocolObject::from_retained(url);
        let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), &writer);
        let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = view.window() else { return false };
        let in_window = window.mouseLocationOutsideOfEventStream();
        let at = view.convertPoint_fromView(in_window, None);
        let size = NSSize::new(48.0, 48.0);
        let frame = NSRect::new(NSPoint::new(at.x - size.width / 2.0, at.y - size.height / 2.0), size);
        unsafe { item.setDraggingFrame_contents(frame, Some(&icon)) };
        // The mouse is still down: use its event, or make an equivalent one.
        let event = app.currentEvent().filter(|event| {
            matches!(event.r#type(), NSEventType::LeftMouseDragged | NSEventType::LeftMouseDown)
        });
        let event = match event {
            Some(event) => event,
            None => match unsafe {
                NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    NSEventType::LeftMouseDragged,
                    in_window,
                    NSEventModifierFlags::empty(),
                    0.0,
                    window.windowNumber(),
                    None,
                    0,
                    1,
                    1.0,
                )
            } {
                Some(event) => event,
                None => return false,
            },
        };
        let items = NSArray::from_retained_slice(&[item]);
        let protocol: &ProtocolObject<dyn NSDraggingSource> = ProtocolObject::from_ref(&*source);
        view.beginDraggingSessionWithItems_event_source(&items, &event, protocol);
        SOURCE.with(|slot| *slot.borrow_mut() = Some(source));
        true
    }
}

/// Start a native drag of `path` from the window (macOS).
#[cfg(target_os = "macos")]
pub fn start(window: &tauri::WebviewWindow, path: &Path) -> Result<(), crate::storage::StorageError> {
    let failed = || crate::storage::StorageError::io("The drag could not start");
    let view = window.ns_view().map_err(|_| failed())? as usize;
    let text = path.to_str().ok_or_else(failed)?.to_string();
    begin_tracking(path);
    let (sender, receiver) = std::sync::mpsc::channel();
    window
        .run_on_main_thread(move || {
            // SAFETY: Tauri's window view, used on the main thread while the window lives.
            let started = unsafe { (view as *const objc2_app_kit::NSView).as_ref() }.is_some_and(|view| native::begin(view, &text));
            let _ = sender.send(started);
        })
        .map_err(|_| failed())?;
    if receiver.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or(false) {
        Ok(())
    } else {
        end_tracking();
        Err(failed())
    }
}

#[cfg(not(target_os = "macos"))]
pub fn start(_window: &tauri::WebviewWindow, _path: &Path) -> Result<(), crate::storage::StorageError> {
    Err(crate::storage::StorageError::unsupported("Dragging out is available on macOS"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_out_offers_copy_and_nothing_else() {
        // NSDragOperationCopy = 1; Link 2, Generic 4, Private 8, Move 16, Delete 32.
        assert_eq!(allowed_operation_bits(), 1, "Copy only: no Move (Finder would move it), no Delete (Dock Trash)");
    }

    #[test]
    fn dropping_the_dragged_file_back_on_arxship_is_not_an_import() {
        let file = PathBuf::from("/tmp/arxship-vault/documents/a.txt");
        assert!(!is_own_drag(std::slice::from_ref(&file)));
        begin_tracking(&file);
        assert!(is_own_drag(std::slice::from_ref(&file)));
        assert!(!is_own_drag(&[PathBuf::from("/Users/x/Desktop/other.txt")]), "a real drop from Finder still imports");
        assert!(!is_own_drag(&[file.clone(), PathBuf::from("/b")]));
        end_tracking();
        assert!(!is_own_drag(&[file]));
    }
}
