//! What a drop does, written by the shell beside the picture that follows the pointer.
#![allow(unsafe_code)]
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::Com::{
    IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL,
};
use windows::Win32::System::Ole::ReleaseStgMedium;
use windows::Win32::UI::Shell::{DROPDESCRIPTION, DROPIMAGE_INVALID, DROPIMAGE_NOIMAGE};

/// Let the shell write it, or keep it silent.
pub(super) fn allow(object: &IDataObject, allowed: bool) {
    let description = DROPDESCRIPTION {
        r#type: if allowed {
            DROPIMAGE_INVALID
        } else {
            DROPIMAGE_NOIMAGE
        },
        ..Default::default()
    };
    unsafe {
        let bytes = std::slice::from_raw_parts(
            (&raw const description).cast::<u8>(),
            std::mem::size_of::<DROPDESCRIPTION>(),
        );
        let allocation = super::data_object::build_bytes_hglobal(bytes);
        if allocation == 0 {
            return;
        }
        let mut medium: STGMEDIUM = std::mem::zeroed();
        medium.tymed = TYMED_HGLOBAL.0 as u32;
        medium.u.hGlobal = HGLOBAL(allocation as *mut _);
        // Explorer's own objects only take a block they may keep.
        if object.SetData(&format(), &medium, true).is_err() {
            ReleaseStgMedium(&mut medium);
        }
    }
}

fn format() -> FORMATETC {
    FORMATETC {
        cfFormat: super::clipboard_formats::cf_drop_description(),
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_shell_is_silenced_and_allowed_again_through_the_data_object() {
        use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
        let object = super::super::data_object::AtlasDataObject::new(
            &[std::path::PathBuf::from(r"C:\fixture.txt")],
            windows::Win32::System::Ole::DROPEFFECT_COPY,
            std::sync::Arc::default(),
        )
        .unwrap();
        for (allowed, kind) in [(false, DROPIMAGE_NOIMAGE), (true, DROPIMAGE_INVALID)] {
            allow(&object, allowed);
            unsafe {
                object.QueryGetData(&format()).ok().unwrap();
                let mut medium = object.GetData(&format()).unwrap();
                let raw = GlobalLock(medium.u.hGlobal).cast::<DROPDESCRIPTION>();
                assert!(!raw.is_null());
                let description = raw.read();
                let _ = GlobalUnlock(medium.u.hGlobal);
                ReleaseStgMedium(&mut medium);
                let (image_type, message) = (description.r#type, description.szMessage);
                assert_eq!(image_type, kind);
                assert_eq!(message[0], 0);
            }
        }
    }
}
