//! Small Win32 helpers more than one module needs.

use windows::core::PWSTR;
use windows::Win32::System::Com::CoTaskMemFree;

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
}
