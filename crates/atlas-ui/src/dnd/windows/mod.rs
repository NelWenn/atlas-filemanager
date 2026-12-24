//! Windows OLE drag-and-drop — platform implementation.
//!
//! # Entry points
//! - [`setup_dnd`] — called once in `App::new`; revokes gpui's drop target,
//!   registers our own, stores the HWND.
//! - [`start_drag_real`] — called from the gpui `on_drag` closure when the
//!   user drags real filesystem paths; blocks via `DoDragDrop` until the drop
//!   completes or is cancelled.
//!
//! # Crate-level `unsafe_code` note
//! The workspace forbids `unsafe_code` globally. Each file in this module
//! uses `#![allow(unsafe_code)]` at the top because COM, HGLOBAL and raw Win32
//! require it. All callers outside `dnd/windows/` are 100% safe.
#![allow(unsafe_code)]

mod archiver_drop;
pub mod clipboard_formats;
pub mod data_object;
mod drop_description;
pub mod drop_target;
pub mod ole_clipboard;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};
use windows::Win32::System::Ole::{IDropSource, IDropTarget};
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY};
use windows::Win32::UI::Shell::SHDoDragDrop;
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, GetCursorPos, PostMessageW, SetWindowLongPtrW, GWLP_WNDPROC,
    WM_CLIPBOARDUPDATE, WM_LBUTTONUP, WM_MOUSEMOVE, WM_USER,
};

use crate::dnd::DropZones;
use crate::ui::drag::DragPicture;
use data_object::AtlasDataObject;
use drop_target::DropPayload;

/// Events pushed by the OLE layer and drained by `App::drain_dnd_queue`.
pub enum DndEvent {
    DevicesChanged,
    ClipboardChanged {
        cut_paths: Vec<PathBuf>,
    },
    TabTransferAccepted {
        tab: atlas_model::layout_tree::TileId,
    },
    /// A ShellNew template file was created on a worker thread in `dir`.
    ShellNewCreated {
        tile: atlas_model::layout_tree::TileId,
        dir: PathBuf,
        path: PathBuf,
    },
    /// Current drag cursor position over the Atlas window.
    DragOver {
        x: f32,
        y: f32,
    },
    /// The external/native drag left the Atlas window.
    DragLeave,
    /// Something was dropped onto an Atlas window.
    DropIn(DropPayload),
    /// An OLE-layer failure the user should see as a toast.
    Error(String),
}

/// Shared queue type between the COM/WndProc layer and the App.
pub type DndQueue = Arc<Mutex<Vec<DndEvent>>>;

// ─── Deferred drag (avoids RefCell double-borrow) ────────────────────────────
//
// `DoDragDrop` runs a nested Win32 message loop. If called directly from a
// gpui event-handler closure (which holds a `borrow_mut` on gpui's App
// RefCell), that nested loop dispatches paint/mouse events → gpui tries a
// second `borrow_mut` → panic.
//
// Fix: the on_drag closure calls `trigger_drag()` which stores the drag params
// in a thread_local and posts WM_ATLAS_START_DRAG.  The message is processed by
// our WndProc hook *after* the on_drag closure returns and the RefCell borrow is
// released.

const WM_MOUSELEAVE: u32 = 0x02A3;

/// Custom Win32 message: start an OLE drag. Posted by `trigger_drag()`.
const WM_ATLAS_START_DRAG: u32 = WM_USER + 0x0D1A;

// Per-window WndProc and queue: multiple Atlas windows must never share a hook.
thread_local! {
    static WINDOW_HOOKS: std::cell::RefCell<std::collections::HashMap<isize, (isize, DndQueue)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

struct PendingDrag {
    hwnd: isize,
    paths: Vec<PathBuf>,
    /// `Some` when dragging from inside an archive (Phase 5).
    archive_items: Option<Vec<(PathBuf, PathBuf)>>,
    /// Where to report extraction errors back to the App.
    queue: Option<DndQueue>,
    picture: Option<DragPicture>,
}

thread_local! {
    static PENDING_DRAG: std::cell::Cell<Option<PendingDrag>> =
        std::cell::Cell::new(None);
}

/// WndProc hook. Intercepts `WM_ATLAS_START_DRAG` and calls `DoDragDrop` there,
/// outside any gpui entity borrow. All other messages are forwarded to the
/// original WndProc.
unsafe extern "system" fn atlas_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let hook = WINDOW_HOOKS.with(|hooks| hooks.borrow().get(&(hwnd.0 as isize)).cloned());
    // Device broadcasts reach this top-level HWND. Queue work after WndProc returns.
    if msg == 0x0219 && matches!(wparam.0, 0x0007 | 0x8000 | 0x8004) {
        if let Some((_, queue)) = &hook {
            push_event(Some(queue), DndEvent::DevicesChanged);
        }
    }
    if msg == WM_CLIPBOARDUPDATE {
        if let Some((_, queue)) = &hook {
            let cut_paths = ole_clipboard::get_clipboard_files()
                .filter(|contents| contents.preferred_move)
                .map(|contents| contents.paths)
                .unwrap_or_default();
            push_event(Some(queue), DndEvent::ClipboardChanged { cut_paths });
        }
    }
    if msg == WM_ATLAS_START_DRAG {
        let pending = PENDING_DRAG.with(|p| p.take());
        if let Some(pd) = pending {
            // The pointer now belongs to the drag: nothing stays lit where it started.
            let _ = PostMessageW(Some(hwnd), WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
            if let Some(items) = pd.archive_items {
                if !items.is_empty() {
                    start_drag_archive(&items, pd.queue.as_ref(), pd.picture.as_ref());
                }
            } else if !pd.paths.is_empty() {
                start_drag_files(&pd.paths, pd.picture.as_ref());
            }
            // DoDragDrop's nested message loop consumes the real WM_LBUTTONUP that
            // ends the drag, so gpui never sees it and leaves cx.active_drag set,
            // causing the drag preview to stay painted after the drag finishes.
            // Inject a synthetic mouse-up so gpui can clean up its drag state.
            inject_mouse_up(HWND(pd.hwnd as *mut _));
        }
        return LRESULT(0);
    }
    let orig = hook.map(|(original, _)| original).unwrap_or(0);
    if orig != 0 {
        // SAFETY: orig is a valid WNDPROC stored during setup_dnd.
        // SAFETY: orig is the valid WNDPROC isize returned by SetWindowLongPtrW.
        let wndproc: windows::Win32::UI::WindowsAndMessaging::WNDPROC =
            std::mem::transmute::<isize, windows::Win32::UI::WindowsAndMessaging::WNDPROC>(orig);
        CallWindowProcW(wndproc, hwnd, msg, wparam, lparam)
    } else {
        LRESULT(0)
    }
}

/// Post a synthetic `WM_LBUTTONUP` at the current cursor position to `hwnd`.
///
/// After `DoDragDrop` returns, the OS drag loop has consumed the real
/// `WM_LBUTTONUP` that released the mouse button. gpui never sees it and
/// therefore never clears `cx.active_drag`, leaving any drag preview element
/// painted indefinitely. Injecting a synthetic mouse-up lets gpui clean up.
///
/// The message is posted (not sent) so it is processed after this WndProc
/// returns; the `WNDPROC` chain forwards it to gpui's handler.
unsafe fn inject_mouse_up(hwnd: HWND) {
    let mut pt = POINT { x: 0, y: 0 };
    let _ = GetCursorPos(&mut pt);
    let _ = ScreenToClient(hwnd, &mut pt);
    // Pack (x, y) into lParam: low word = x, high word = y.
    let lparam = LPARAM(((pt.y as u32) << 16 | (pt.x as u16 as u32)) as isize);
    let _ = PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), lparam);
    // Nor has gpui seen where the pointer went meanwhile.
    let _ = PostMessageW(Some(hwnd), WM_MOUSEMOVE, WPARAM(0), lparam);
}

/// Install the Atlas WndProc hook for `hwnd`. Called once from `setup_dnd`.
fn install_wndproc_hook(hwnd: HWND, queue: DndQueue) {
    unsafe {
        let orig = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, atlas_wndproc as *const () as isize);
        WINDOW_HOOKS.with(|hooks| hooks.borrow_mut().insert(hwnd.0 as isize, (orig, queue)));
        if let Err(error) = AddClipboardFormatListener(hwnd) {
            tracing::warn!(?error, "cannot listen for shell clipboard changes");
        }
    }
}

/// Schedule an OLE drag to start on the next Win32 message, outside any
/// gpui entity borrow. Safe to call from a gpui event-handler closure.
///
/// `archive_items` is `Some` when dragging virtual files from an archive.
pub fn trigger_drag(
    hwnd_raw: isize,
    paths: Vec<PathBuf>,
    archive_items: Option<Vec<(PathBuf, PathBuf)>>,
    queue: Option<DndQueue>,
    picture: Option<DragPicture>,
) {
    PENDING_DRAG.with(|p| {
        p.set(Some(PendingDrag {
            hwnd: hwnd_raw,
            paths,
            archive_items,
            queue,
            picture,
        }));
    });
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd_raw as *mut _)),
            WM_ATLAS_START_DRAG,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

// ─── setup_dnd ───────────────────────────────────────────────────────────────

/// Per-window drag-and-drop state shared between the COM vtable and the App.
pub struct DndState {
    hwnd: isize,
    /// Drop target COM object — kept alive here (COM refcount).
    #[allow(dead_code)]
    target: IDropTarget,
    /// Drop zones updated every render frame (when a drag is active).
    pub zones: Arc<Mutex<DropZones>>,
    /// Events pushed by the OLE layer; drained by `App` each tick.
    pub action_queue: DndQueue,
}

impl Drop for DndState {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveClipboardFormatListener(HWND(self.hwnd as *mut _));
        }
        // The original procedure remains installed until GPUI destroys the HWND.
    }
}

/// Register Atlas as the OLE drop target for `hwnd`, replacing gpui's default.
///
/// `scale_factor` converts Win32 screen pixels to logical gpui pixels (HiDPI).
///
/// # Panics
/// Panics in debug builds if `RegisterDragDrop` fails. In release builds the
/// error is logged and `None` is returned.
pub fn setup_dnd(hwnd_raw: isize, scale_factor: f32) -> Option<DndState> {
    let hwnd = HWND(hwnd_raw as *mut _);
    let zones = Arc::new(Mutex::new(DropZones::default()));
    let action_queue = Arc::new(Mutex::new(Vec::new()));

    match drop_target::AtlasDropTarget::register(
        hwnd,
        scale_factor,
        zones.clone(),
        action_queue.clone(),
    ) {
        Ok(target) => {
            install_wndproc_hook(hwnd, action_queue.clone());
            let cut_paths = ole_clipboard::get_clipboard_files()
                .filter(|contents| contents.preferred_move)
                .map(|contents| contents.paths)
                .unwrap_or_default();
            push_event(
                Some(&action_queue),
                DndEvent::ClipboardChanged { cut_paths },
            );
            Some(DndState {
                hwnd: hwnd_raw,
                target,
                zones,
                action_queue,
            })
        }
        Err(err) => {
            tracing::error!(?err, "failed to register Atlas drop target");
            debug_assert!(false, "RegisterDragDrop failed: {err}");
            None
        }
    }
}

// ─── start_drag_real ─────────────────────────────────────────────────────────

/// Start an OLE drag of real filesystem `paths`. Blocks until it is dropped or cancelled.
/// A receiving application must never be allowed to trigger source deletion merely by
/// reporting MOVE.
///
/// # Blocking behaviour
/// `SHDoDragDrop` runs a nested Win32 message loop. During this loop:
/// - Mouse events go to the OS drag subsystem, not to our WndProc.
/// - WM_PAINT is serviced by DirectX/gpui's existing compositor; no re-entrant
///   `&mut App` access occurs (render is a separate path from event dispatch).
fn start_drag_real(paths: &[PathBuf], allowed: DROPEFFECT, picture: Option<&DragPicture>) {
    let performed = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let Some(data_obj) = AtlasDataObject::new(paths, allowed, performed.clone()) else {
        tracing::error!("drag aborted: CF_HDROP allocation failed");
        return;
    };
    if let Some(Err(error)) = picture.map(|picture| show_picture(&data_obj, picture)) {
        tracing::warn!(?error, "nothing follows the pointer during this drag");
    }
    // The shell brings its own source: it keeps cursor, picture and label in step.
    let effect = unsafe { SHDoDragDrop(None, &data_obj, None::<&IDropSource>, allowed) };
    tracing::debug!(
        allowed = allowed.0,
        ?effect,
        // Some targets only report via CFSTR_PERFORMEDDROPEFFECT on the data object.
        performed = performed.load(std::sync::atomic::Ordering::Relaxed),
        paths = paths.len(),
        "dnd drag-out completed"
    );
}

/// Give the shell the picture to carry under the pointer; it then writes there what a drop does.
fn show_picture(data: &IDataObject, picture: &DragPicture) -> windows::core::Result<()> {
    use windows::Win32::Foundation::{COLORREF, E_INVALIDARG, SIZE};
    use windows::Win32::Graphics::Gdi::{
        CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{
        CLSID_DragDropHelper, IDragSourceHelper2, DSH_ALLOWDROPDESCRIPTIONTEXT, SHDRAGIMAGE,
    };
    let size = picture.image.size(0);
    let (cx, cy) = (size.width.0, size.height.0);
    let pixels = picture.image.as_bytes(0).ok_or(E_INVALIDARG)?;
    let (x, y) = picture.grip();
    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: cx,
        // Top row first.
        biHeight: -cy,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    unsafe {
        let helper: IDragSourceHelper2 =
            CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)?;
        helper.SetFlags(DSH_ALLOWDROPDESCRIPTIONTEXT.0 as u32)?;
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        // SAFETY: a 32-bit section of cx by cy holds exactly the bytes of the picture.
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
        let image = SHDRAGIMAGE {
            sizeDragImage: SIZE { cx, cy },
            ptOffset: POINT { x, y },
            hbmpDragImage: bitmap,
            crColorKey: COLORREF(u32::MAX),
        };
        // The shell owns the bitmap once it accepts it.
        helper.InitializeFromBitmap(&image, data).inspect_err(|_| {
            let _ = DeleteObject(bitmap.into());
        })
    }
}

fn push_event(queue: Option<&DndQueue>, event: DndEvent) {
    if let Some(q) = queue {
        if let Some(mut q) = q.lock().or_else(atlas_model::sync::recover).ok() {
            q.push(event);
            crate::ui_wake::wake();
        }
    }
}

/// Outgoing drag for real filesystem files.
///
/// Advertises `COPY | MOVE | LINK` so Windows Explorer / Desktop can perform its
/// native optimized move on the same volume (and copy across volumes), while
/// Atlas still never deletes source files based on `DoDragDrop`'s return value.
fn start_drag_files(paths: &[PathBuf], picture: Option<&DragPicture>) {
    let allowed = DROPEFFECT_COPY
        | windows::Win32::System::Ole::DROPEFFECT_MOVE
        | windows::Win32::System::Ole::DROPEFFECT_LINK;
    start_drag_real(paths, allowed, picture);
}

/// Phase 5: Start an OLE drag of virtual files (inside an archive).
///
/// Extracts `items` (archive_path, inner_path pairs) to a session-unique temp
/// directory synchronously, then starts a copy-only drag.
/// The temp directory is left on disk; the OS (or next startup) cleans it up.
fn start_drag_archive(
    items: &[(PathBuf, PathBuf)],
    queue: Option<&DndQueue>,
    picture: Option<&DragPicture>,
) {
    if items.is_empty() {
        return;
    }

    // Build a unique temp session dir under %TEMP%\atlas-dnd.
    let session = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros())
        .unwrap_or(0);
    let temp_dir = std::env::temp_dir()
        .join("atlas-dnd")
        .join(session.to_string());
    let failed = |path: &Path| {
        let name = atlas_core::util::display::display_name(path);
        DndEvent::Error(rust_i18n::t!("fs_sync_open_err", path = name).into_owned())
    };
    if let Err(e) = std::fs::create_dir_all(&temp_dir) {
        tracing::warn!("no temporary folder to extract a drag into: {e}");
        push_event(queue, failed(&temp_dir));
        return;
    }

    // Group by archive so each archive is opened once.
    let mut by_archive: std::collections::HashMap<PathBuf, Vec<PathBuf>> =
        std::collections::HashMap::new();
    for (archive, inner) in items {
        by_archive
            .entry(archive.clone())
            .or_default()
            .push(inner.clone());
    }

    let mut extracted: Vec<PathBuf> = Vec::new();
    for (archive_path, inners) in &by_archive {
        let Some(provider) = atlas_core::fs::archive::open(archive_path) else {
            push_event(queue, failed(archive_path));
            continue;
        };
        for inner in inners {
            let name = inner
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".to_string());
            let dest = temp_dir.join(&name);
            match provider.extract_to(inner, &dest) {
                Ok(()) => extracted.push(dest),
                Err(e) => {
                    tracing::warn!("could not extract a dragged file: {e}");
                    push_event(queue, failed(inner));
                }
            }
        }
    }

    if extracted.is_empty() {
        return;
    }

    // Virtual items are always COPY — the source lives in a zip, not on disk.
    start_drag_real(&extracted, DROPEFFECT_COPY, picture);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_takes_the_picture_of_a_drag() {
        use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
        use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
        use windows::Win32::System::Ole::OleInitialize;
        let paths = [PathBuf::from(r"C:\fixture.txt")];
        let object = AtlasDataObject::new(&paths, DROPEFFECT_COPY, Arc::default()).unwrap();
        unsafe { OleInitialize(None) }.unwrap();
        show_picture(&object, &DragPicture::sample()).unwrap();
        let format = FORMATETC {
            cfFormat: unsafe {
                RegisterClipboardFormatW(windows::core::w!("DragImageBits")) as u16
            },
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        assert!(unsafe { object.QueryGetData(&format) }.is_ok());
    }
}
