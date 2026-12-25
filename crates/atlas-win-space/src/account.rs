//! The Windows account of the person, for the first profile. [`name`] may ask the network of a
//! company: not on the UI thread.
use crate::{integration::Key, Handle};
use std::{
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    NetworkManagement::NetManagement::{NetApiBufferFree, NetUserGetInfo, USER_INFO_10},
    Security::{
        Authentication::Identity::{GetUserNameExW, NameDisplay},
        Authorization::ConvertSidToStringSidW,
        GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER,
    },
    System::{
        Registry::HKEY_LOCAL_MACHINE,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

/// The name shown at sign-in, else the user name.
pub fn name() -> Option<String> {
    let filled = |name: String| Some(name.trim().to_owned()).filter(|name| !name.is_empty());
    let user = std::env::var("USERNAME").ok();
    // The company first: a local account can have the same user name.
    company_name()
        .and_then(filled)
        .or_else(|| local_name(user.as_deref()?).and_then(filled))
        .or_else(|| user.and_then(filled))
}

/// # Safety
/// `text` is null, or points to units that end with a zero.
unsafe fn read(text: *const u16) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let length = (0..).take_while(|&at| *text.add(at) != 0).count();
    Some(String::from_utf16_lossy(std::slice::from_raw_parts(
        text, length,
    )))
}

/// Of an account of this computer, also one signed in with a Microsoft account.
fn local_name(user: &str) -> Option<String> {
    let user = crate::wide(user.as_ref());
    let mut found = null_mut();
    // SAFETY: the name ends with a zero. On success the buffer holds a USER_INFO_10, read before
    // it is given back.
    unsafe {
        if NetUserGetInfo(null(), user.as_ptr(), 10, &mut found) != 0 {
            return None;
        }
        let name = read((*found.cast::<USER_INFO_10>()).usri10_full_name);
        NetApiBufferFree(found.cast());
        name
    }
}

/// Of an account of a company, as its directory writes it.
fn company_name() -> Option<String> {
    let mut buffer = [0; 256];
    let mut length = buffer.len() as u32;
    // SAFETY: the buffer and its length outlive the call, which writes the length used.
    let done = unsafe { GetUserNameExW(NameDisplay, buffer.as_mut_ptr(), &mut length) };
    (done != 0).then(|| String::from_utf16_lossy(&buffer[..(length as usize).min(buffer.len())]))
}

/// The largest account picture; `None` when the person never chose one.
pub fn picture() -> Option<PathBuf> {
    let path = format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\AccountPicture\Users\{}",
        sid()?
    );
    let pictures = Key::open_in(HKEY_LOCAL_MACHINE, &path, false).ok()??;
    [1080, 448, 424, 240, 208, 200, 192, 96, 64, 48, 40, 32]
        .into_iter()
        .filter_map(|size| pictures.get(&format!("Image{size}")).ok()?)
        .map(|value| PathBuf::from(value.as_text()))
        .find(|picture| picture.is_file())
}

/// The identifier of the account, `S-1-5-…`.
fn sid() -> Option<String> {
    // Aligned for the structure; the identifier it points to follows it.
    let mut buffer = [0_usize; 32];
    // SAFETY: each buffer outlives its call and is passed with its size; the token is closed by
    // `Handle` and the text is read before it is freed.
    unsafe {
        let mut token = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = Handle(token);
        let size = std::mem::size_of_val(&buffer) as u32;
        let mut used = 0;
        let buffer = buffer.as_mut_ptr();
        if GetTokenInformation(token.0, TokenUser, buffer.cast(), size, &mut used) == 0 {
            return None;
        }
        let mut text = null_mut();
        if ConvertSidToStringSidW((*buffer.cast::<TOKEN_USER>()).User.Sid, &mut text) == 0 {
            return None;
        }
        let sid = read(text);
        LocalFree(text as _);
        sid
    }
}
