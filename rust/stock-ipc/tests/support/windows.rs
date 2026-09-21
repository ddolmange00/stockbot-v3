use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{NonNull, null_mut};

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

// W32Time's per-service SID is a dedicated principal, distinct from the shared
// LocalService account its process may use. This fixture only resolves the
// existing Windows service identity; it neither starts nor configures a service
// and is never deployment configuration for stock-execd.
pub const DEDICATED_SERVICE_SID: &str =
    "S-1-5-80-4267341169-2882910712-659946508-2704364837-2204554466";

/// Owns exactly one successful Win32 LocalAlloc-family allocation.
pub struct LocalAllocation(pub NonNull<c_void>);

impl LocalAllocation {
    pub fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }
}

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // SAFETY: this pointer came from a successful SID/SDDL conversion and
        // is uniquely owned here. Both APIs require LocalFree, not Rust free.
        unsafe { LocalFree(self.as_ptr()) };
    }
}

pub fn current_user_sid() -> io::Result<String> {
    let mut token = null_mut();
    // SAFETY: the pseudo process handle is valid; token is writable output.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful OpenProcessToken transfers one owned handle.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut bytes = 0;
    // SAFETY: a null/zero buffer is the documented size query; output is valid.
    let result =
        unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut bytes) };
    let error = io::Error::last_os_error();
    if result != 0 || error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
        return Err(error);
    }
    if (bytes as usize) < size_of::<TOKEN_USER>() {
        return Err(io::Error::other("invalid TokenUser buffer size"));
    }
    // Pointer-aligned storage for TOKEN_USER and its inline SID, never Vec<u8>
    // cast to an aligned struct. The buffer stays alive during SID conversion.
    let mut storage = vec![0_usize; (bytes as usize).div_ceil(size_of::<usize>())];
    // SAFETY: storage has the required alignment and at least `bytes` capacity.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            storage.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful TokenUser query initialized a TOKEN_USER in storage.
    let user = unsafe { &*storage.as_ptr().cast::<TOKEN_USER>() };
    let mut text = null_mut();
    // SAFETY: user.Sid remains valid in storage; text receives a LocalAlloc string.
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let allocation = LocalAllocation(
        NonNull::new(text.cast()).ok_or_else(|| io::Error::other("null SID string"))?,
    );
    let mut len = 0;
    // SAFETY: the successful API guarantees a null-terminated UTF-16 string.
    unsafe {
        while *text.add(len) != 0 {
            len += 1;
        }
    }
    // SAFETY: len counts the initialized UTF-16 string excluding its terminator.
    let sid = String::from_utf16(unsafe { std::slice::from_raw_parts(text, len) })
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
    drop(allocation);
    sid
}
