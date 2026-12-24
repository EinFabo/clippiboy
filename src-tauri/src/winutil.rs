//! Small Win32 helpers more than one module needs.

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Takes a wide string COM allocated for the caller (`IMMDevice::GetId`,
/// `GetDisplayName`, `GetAllocatedString` …): copies it out and frees it.
/// A `PWSTR` has no `Drop`, so each one not freed stays for good — and the
/// device list is read every two seconds.
///
/// # Safety
/// `text` must be null or a NUL-terminated string from `CoTaskMemAlloc`,
/// not used again afterwards.
pub(crate) unsafe fn take_co_string(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let out = text.to_string().ok();
    CoTaskMemFree(Some(text.0 as *const _));
    out
}

/// Text or a path as Windows takes it: UTF-16 with a closing NUL. A path
/// goes through as it is (`encode_wide`), unpaired surrogates in a file name
/// included.
pub(crate) fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    text.as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// A fixed-length wide field of a Win32 struct (`szDevice`, a GDI device
/// name) as text, up to its first NUL.
pub(crate) fn from_wide_field(field: &[u16]) -> String {
    let len = field.iter().position(|c| *c == 0).unwrap_or(field.len());
    String::from_utf16_lossy(&field[..len])
}

/// The full path of a process's exe, by pid. Needs only
/// `PROCESS_QUERY_LIMITED_INFORMATION`, so it works for games running as
/// administrator too.
pub(crate) fn image_path(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed again; `image_path_of` only reads into a buffer of ours.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let path = image_path_of(process);
        let _ = CloseHandle(process);
        path
    }
}

/// [`image_path`] for a process handle already open with at least
/// `PROCESS_QUERY_LIMITED_INFORMATION`. A path past `MAX_PATH` (long paths
/// on, a deep Steam library) gets a second try with room for the longest
/// one Windows allows; a buffer of 260 failed there and the game went
/// unrecognised.
///
/// # Safety
/// `process` must be a valid process handle.
pub(crate) unsafe fn image_path_of(process: HANDLE) -> Option<String> {
    for size in [1024usize, 32_768] {
        let mut buf = vec![0u16; size];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
        {
            return Some(String::from_utf16_lossy(&buf[..len as usize]));
        }
    }
    None
}

/// The file name of an exe path, "C:\\Games\\x.exe" → "x.exe".
pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::CoTaskMemAlloc;

    #[test]
    fn a_null_string_is_none() {
        assert_eq!(unsafe { take_co_string(PWSTR::null()) }, None);
    }

    #[test]
    fn a_com_string_is_copied_out() {
        let wide: Vec<u16> = "{0.0.0.00000000}.{abc}".encode_utf16().chain([0]).collect();
        unsafe {
            let p = CoTaskMemAlloc(wide.len() * 2) as *mut u16;
            assert!(!p.is_null());
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            assert_eq!(
                take_co_string(PWSTR(p)).as_deref(),
                Some("{0.0.0.00000000}.{abc}")
            );
        }
    }

    #[test]
    fn the_own_process_names_its_exe() {
        let path = image_path(std::process::id()).expect("own exe");
        let own = std::env::current_exe().unwrap();
        assert_eq!(
            file_name(&path),
            own.file_name().unwrap().to_string_lossy().as_ref()
        );
    }

    #[test]
    fn a_wide_field_ends_at_its_nul() {
        assert_eq!(from_wide_field(&[0x5c, 0x5c, 0, 0x41]), "\\\\");
        assert_eq!(from_wide_field(&[0x41, 0x42]), "AB");
        assert_eq!(from_wide_field(&[0; 4]), "");
    }

    #[test]
    fn wide_text_ends_in_a_nul() {
        assert_eq!(wide("a€"), vec![0x61, 0x20ac, 0]);
        assert_eq!(
            wide(std::path::Path::new("C:\\x")),
            vec![67, 58, 92, 120, 0]
        );
        assert_eq!(wide(""), vec![0]);
    }

    #[test]
    fn the_file_name_is_the_last_part() {
        assert_eq!(file_name("C:\\a\\b.exe"), "b.exe");
        assert_eq!(file_name("C:/a/b.exe"), "b.exe");
        assert_eq!(file_name("b.exe"), "b.exe");
    }
}
