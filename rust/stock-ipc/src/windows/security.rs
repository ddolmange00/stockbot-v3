use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{NonNull, null_mut};

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Owns exactly one successful Win32 LocalAlloc-family allocation.
pub(super) struct LocalAllocation(NonNull<c_void>);

impl LocalAllocation {
    pub(super) fn as_ptr(&self) -> *mut c_void {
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

pub(super) fn current_user_sid() -> io::Result<String> {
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

/// A protected DACL, with no inherited ACEs and no ambient/default grants.
pub(super) struct PipeSecurity(LocalAllocation);

impl PipeSecurity {
    pub(super) fn new() -> io::Result<Self> {
        let user = current_user_sid()?;
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;{user})(A;;GA;;;S-1-5-18)")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let mut descriptor = null_mut();
        // SAFETY: sddl is null-terminated and descriptor is a writable out pointer.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(LocalAllocation(NonNull::new(descriptor).ok_or_else(
            || io::Error::other("null security descriptor"),
        )?)))
    }

    // The descriptor owner must outlive the synchronous CreateNamedPipe call.
    pub(super) fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.as_ptr(),
            bInheritHandle: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Execution;
    use crate::windows::Endpoint;
    use windows_sys::Win32::Foundation::{GENERIC_ALL, GetHandleInformation, HANDLE_FLAG_INHERIT};
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, DACL_SECURITY_INFORMATION, GetAce, GetSecurityDescriptorControl,
        SE_DACL_PROTECTED,
    };

    #[tokio::test]
    async fn installed_pipe_dacl_allows_only_current_user_and_system_and_handle_is_not_inherited() {
        let endpoint =
            Endpoint::<Execution>::new(&format!("acl-test-{}", std::process::id())).unwrap();
        let pipe = endpoint.bind(1_000_000_000).unwrap();
        let handle = pipe.raw_handle().unwrap();
        let mut flags = 0;
        // SAFETY: the pipe owns this live handle; flags is writable.
        assert_ne!(unsafe { GetHandleInformation(handle, &mut flags) }, 0);
        assert_eq!(flags & HANDLE_FLAG_INHERIT, 0);
        let mut dacl = null_mut();
        let mut descriptor = null_mut();
        // SAFETY: all requested outputs are writable. GetSecurityInfo allocates
        // a descriptor whose DACL pointer remains valid until LocalFree below.
        assert_eq!(
            unsafe {
                GetSecurityInfo(
                    handle,
                    SE_KERNEL_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    &mut dacl,
                    null_mut(),
                    &mut descriptor,
                )
            },
            0
        );
        let descriptor = LocalAllocation(NonNull::new(descriptor).unwrap());
        assert!(!dacl.is_null(), "NULL DACL would allow everybody");
        let mut control = 0;
        let mut revision = 0;
        // SAFETY: the OS returned a valid descriptor; outputs are writable.
        assert_ne!(
            unsafe {
                GetSecurityDescriptorControl(descriptor.as_ptr(), &mut control, &mut revision)
            },
            0
        );
        assert_ne!(control & SE_DACL_PROTECTED, 0);
        // SAFETY: the OS returned a non-null ACL contained in the live descriptor.
        let count = unsafe { (*dacl).AceCount };
        assert_eq!(count, 2, "no additional trustees or inherited grants");
        let mut trustees = Vec::new();
        for index in 0..u32::from(count) {
            let mut ace = null_mut();
            // SAFETY: index is in the OS ACL; ace receives a borrowed ACE.
            assert_ne!(unsafe { GetAce(dacl, index, &mut ace) }, 0);
            // SAFETY: ACE header is present in every successfully returned ACE.
            let header = unsafe { &*ace.cast::<windows_sys::Win32::Security::ACE_HEADER>() };
            assert_eq!(header.AceType, 0, "ACCESS_ALLOWED_ACE only");
            assert_eq!(header.AceFlags, 0, "no inheritance flags");
            // SAFETY: header identifies ACCESS_ALLOWED_ACE; its embedded SID
            // extends from SidStart within the OS-owned ACE allocation.
            let allowed = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
            // Windows may map GA to FILE_ALL_ACCESS when installing the DACL.
            assert!(allowed.Mask == GENERIC_ALL || allowed.Mask == 0x001f_01ff);
            let sid = std::ptr::addr_of!(allowed.SidStart).cast_mut().cast();
            let mut text = null_mut();
            // SAFETY: sid points at the live, OS-validated ACE SID.
            assert_ne!(unsafe { ConvertSidToStringSidW(sid, &mut text) }, 0);
            let _text = LocalAllocation(NonNull::new(text.cast()).unwrap());
            let mut len = 0;
            // SAFETY: conversion succeeded and returns a terminated UTF-16 string.
            unsafe {
                while *text.add(len) != 0 {
                    len += 1;
                }
            }
            // SAFETY: the preceding scan bounded the initialized UTF-16 string.
            trustees.push(
                String::from_utf16(unsafe { std::slice::from_raw_parts(text, len) }).unwrap(),
            );
        }
        assert!(
            !trustees
                .iter()
                .any(|sid| sid == "S-1-1-0" || sid == "S-1-5-7")
        );
        let mut expected = vec![current_user_sid().unwrap(), "S-1-5-18".to_owned()];
        trustees.sort();
        expected.sort();
        assert_eq!(trustees, expected);
    }
}
