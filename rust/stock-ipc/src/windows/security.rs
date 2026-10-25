use std::ffi::c_void;
use std::io;
use std::ptr::{NonNull, null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    ConvertStringSidToSidW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    LookupAccountSidW, SECURITY_ATTRIBUTES, SidTypeUser, SidTypeWellKnownGroup,
};

/// Owns exactly one successful Win32 LocalAlloc-family allocation.
struct LocalAllocation(NonNull<c_void>);

impl LocalAllocation {
    fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }
}

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // SAFETY: successful SID/SDDL conversions transfer a LocalAlloc pointer.
        unsafe { LocalFree(self.as_ptr()) };
    }
}

/// Required, distinct runtime and execd identities resolved on this Windows host.
/// No ambient identity or privileged fallback is included. Protect deployment
/// configuration: all processes carrying either SID share this authorization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipeIdentities {
    runtime: String,
    execd: String,
    /// The pipe object's owner, when the descriptor names one ([`Self::for_same_principal`]);
    /// otherwise the creating token's default owner.
    owner: Option<String>,
}

impl PipeIdentities {
    /// Explicit local human-control identities. The physical console may run
    /// under the runtime owner; this does not relax the dedicated execd policy.
    pub fn for_human_control(runtime: &str, operator: &str) -> io::Result<Self> {
        Ok(Self {
            runtime: resolve_sid(runtime)?,
            execd: resolve_sid(operator)?,
            owner: None,
        })
    }
    /// Validate two canonical numeric SIDs using Windows parsing and account
    /// lookup. Both must resolve to user accounts or service identities (including
    /// per-service SIDs). Execd must use a dedicated identity: SYSTEM, LocalService
    /// and NetworkService are shared accounts and are rejected for that role.
    /// Groups, aliases, missing/unmapped SIDs and duplicates fail closed. A
    /// service/account must be provisioned before calling this; deployment owns
    /// its least-privilege permissions and exclusive use by execd.
    /// Resolution is synchronous; configure once before starting the I/O loop.
    pub fn from_sids(runtime: &str, execd: &str) -> io::Result<Self> {
        let runtime = resolve_sid(runtime)?;
        let execd = resolve_sid(execd)?;
        if runtime == execd {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "runtime and execd must have distinct Windows SIDs",
            ));
        }
        if matches!(execd.as_str(), "S-1-5-18" | "S-1-5-19" | "S-1-5-20") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "execd requires a dedicated Windows identity, not a shared built-in service account",
            ));
        }
        Ok(Self {
            runtime,
            execd,
            owner: None,
        })
    }

    /// One principal on both ends: the live execd of a deployment whose owner
    /// recorded the release of its own identity (stock-host
    /// `safety::LiveSamePrincipal`, `STAGE-BOUNDARIES.md` §9-5) runs as the
    /// runtime's own user. The pipe's DACL then names that one user; the
    /// shared built-in service accounts stay refused, as for `from_sids`, and
    /// so do groups. The caller holds the release; nothing here relaxes
    /// `from_sids` for any other pipe.
    ///
    /// The descriptor also names that user the pipe's owner: the client checks
    /// the owner ([`pipe_owner_sid`]), and an elevated administrator's token
    /// would otherwise make it `BUILTIN\Administrators` (2026-10-26: the
    /// runtime refused the live execd's pipe, `EXECUTION_PEER_REFUSED`).
    pub fn for_same_principal(sid: &str) -> io::Result<Self> {
        let sid = resolve_sid(sid)?;
        if matches!(sid.as_str(), "S-1-5-18" | "S-1-5-19" | "S-1-5-20") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a same-principal pipe requires a user identity, not a shared built-in service \
                 account",
            ));
        }
        Ok(Self {
            runtime: sid.clone(),
            execd: sid.clone(),
            owner: Some(sid),
        })
    }
}

/// Read the actual process token owner. This is OS evidence, not a wire claim.
pub fn process_user_sid(pid: Option<u32>) -> io::Result<String> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Security::TOKEN_QUERY;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let process = if let Some(pid) = pid {
        // SAFETY: opens only a query handle for the OS-reported peer PID.
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: OpenProcess transferred this handle.
        Some(unsafe { OwnedHandle::from_raw_handle(raw) })
    } else {
        None
    };
    // SAFETY: the current-process pseudo handle needs no ownership transfer.
    let handle = process.as_ref().map_or_else(
        || unsafe { GetCurrentProcess() },
        AsRawHandle::as_raw_handle,
    );
    let mut raw = null_mut();
    // SAFETY: live process handle and writable token output.
    if unsafe { OpenProcessToken(handle, TOKEN_QUERY, &mut raw) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful OpenProcessToken transfers a handle.
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    token_user_sid(&token)
}

/// The connected client's token user, read by impersonating it at the level
/// the client granted (identification is enough; tokio's client asks for it by
/// default) — OS evidence of a client of **another account**, whose process
/// token this process may not open (`process_user_sid(Some(pid))` is then
/// denied). Call it only once the server has read from the pipe: before that,
/// Windows may refuse the impersonation (`ERROR_CANNOT_IMPERSONATE`) — some
/// builds answer anyway (Windows 11 26200, 2026-10-19), so no caller relies on
/// the refusal. The impersonation ends before this returns; a thread that
/// cannot end it aborts the process rather than go on as the client.
///
/// # Errors
///
/// The impersonation or the token read refused.
// `pipe` is a kernel handle value, never dereferenced in this process: a stale
// or foreign value makes the call fail (ERROR_INVALID_HANDLE), not read memory.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn pipe_client_user_sid(pipe: std::os::windows::io::RawHandle) -> io::Result<String> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Security::{RevertToSelf, TOKEN_QUERY};
    use windows_sys::Win32::System::Pipes::ImpersonateNamedPipeClient;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};
    // SAFETY: a borrowed live server pipe handle.
    if unsafe { ImpersonateNamedPipeClient(pipe) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut raw = null_mut();
    // SAFETY: this thread's pseudo handle; `OpenAsSelf` checks the open
    // against the process's own token; `raw` is writable.
    let opened = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut raw) };
    let error = io::Error::last_os_error();
    // SAFETY: ends this thread's impersonation whatever the open did.
    if unsafe { RevertToSelf() } == 0 {
        std::process::abort();
    }
    if opened == 0 {
        return Err(error);
    }
    // SAFETY: successful OpenThreadToken transfers a handle.
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    token_user_sid(&token)
}

/// The owner of the pipe object behind a client's handle: the server's token
/// owner when it created the instance (the pipe's SDDL sets no owner, except a
/// same-principal pipe's, which names its user) — what a
/// client can prove of a server of **another account**, whose process it may
/// not open. A process without restore privilege cannot set another
/// principal as an object's owner, so a squatter's pipe names the squatter.
///
/// # Errors
///
/// The descriptor unreadable (the handle needs `READ_CONTROL`, which a
/// `GENERIC_READ` client handle has) or ownerless.
// As `pipe_client_user_sid`: a kernel handle value the OS validates, not a pointer read here.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn pipe_owner_sid(pipe: std::os::windows::io::RawHandle) -> io::Result<String> {
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
    use windows_sys::Win32::Security::OWNER_SECURITY_INFORMATION;
    let mut owner = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: a borrowed live pipe handle; every output is writable; the
    // descriptor is LocalAlloc-owned and `owner` points into it.
    let status = unsafe {
        GetSecurityInfo(
            pipe,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let _descriptor = LocalAllocation(
        NonNull::new(descriptor).ok_or_else(|| io::Error::other("null security descriptor"))?,
    );
    if owner.is_null() {
        return Err(io::Error::other("pipe without an owner"));
    }
    sid_string(owner)
}

/// The user SID of an open token (`TokenUser`), canonical numeric text.
fn token_user_sid(token: &std::os::windows::io::OwnedHandle) -> io::Result<String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_USER, TokenUser};
    let mut bytes = 0;
    // SAFETY: null/zero requests the required buffer size.
    let status =
        unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut bytes) };
    let error = io::Error::last_os_error();
    if status != 0 || error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
        return Err(error);
    }
    if (bytes as usize) < size_of::<TOKEN_USER>() {
        return Err(io::Error::other("invalid token size"));
    }
    let mut storage = vec![0_usize; (bytes as usize).div_ceil(size_of::<usize>())];
    // SAFETY: aligned storage is at least the OS-requested size.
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
    // SAFETY: successful query initialized TOKEN_USER and its inline SID.
    let user = unsafe { &*storage.as_ptr().cast::<TOKEN_USER>() };
    sid_string(user.User.Sid)
}

/// Canonical numeric text of a SID the caller keeps alive.
fn sid_string(sid: *mut c_void) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: the caller keeps the SID alive through conversion; text is
    // writable output.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _allocation = LocalAllocation(
        NonNull::new(text.cast()).ok_or_else(|| io::Error::other("null SID string"))?,
    );
    let mut len = 0;
    // SAFETY: Windows returns a terminated UTF-16 string.
    unsafe {
        while *text.add(len) != 0 {
            len += 1;
        }
    }
    // SAFETY: len covers the initialized string, without its terminator.
    String::from_utf16(unsafe { std::slice::from_raw_parts(text, len) })
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn resolve_sid(input: &str) -> io::Result<String> {
    if !input.starts_with("S-1-") || input.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a canonical numeric Windows SID",
        ));
    }
    let text: Vec<u16> = input.encode_utf16().chain(Some(0)).collect();
    let mut sid = null_mut();
    // SAFETY: text is terminated; sid receives a LocalAlloc-owned SID.
    if unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let sid =
        LocalAllocation(NonNull::new(sid).ok_or_else(|| io::Error::other("null resolved SID"))?);
    let mut canonical = null_mut();
    // SAFETY: sid is an OS-parsed SID and canonical is writable output.
    if unsafe { ConvertSidToStringSidW(sid.as_ptr(), &mut canonical) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _canonical = LocalAllocation(
        NonNull::new(canonical.cast()).ok_or_else(|| io::Error::other("null SID string"))?,
    );
    // Compare including the terminator. This rejects aliases, noncanonical
    // spelling, and any suffix accepted/ignored by the Windows parser; only a
    // complete OS-generated numeric SID can enter the SDDL below.
    for (index, expected) in text.iter().enumerate() {
        // SAFETY: previous iterations matched nonzero UTF-16 units, so this
        // position is still within the OS-owned null-terminated string.
        if unsafe { *canonical.add(index) } != *expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "noncanonical Windows SID",
            ));
        }
    }
    let mut name_len = 0;
    let mut domain_len = 0;
    let mut kind = 0;
    // SAFETY: null/zero buffers request sizes; sid remains live throughout.
    let result = unsafe {
        LookupAccountSidW(
            null(),
            sid.as_ptr(),
            null_mut(),
            &mut name_len,
            null_mut(),
            &mut domain_len,
            &mut kind,
        )
    };
    let error = io::Error::last_os_error();
    if result != 0 || error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
        return Err(error);
    }
    let mut name = vec![0_u16; name_len as usize];
    let mut domain = vec![0_u16; domain_len as usize];
    // SAFETY: both buffers match the lengths requested by Windows. Any lookup
    // failure (including a disappearing account or changed size) is propagated.
    if unsafe {
        LookupAccountSidW(
            null(),
            sid.as_ptr(),
            name.as_mut_ptr(),
            &mut name_len,
            domain.as_mut_ptr(),
            &mut domain_len,
            &mut kind,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let service = matches!(input, "S-1-5-18" | "S-1-5-19" | "S-1-5-20")
        || input
            .strip_prefix("S-1-5-80-")
            .is_some_and(|parts| parts.split('-').count() == 5);
    if kind != SidTypeUser && !(kind == SidTypeWellKnownGroup && service) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "pipe identity must be a user or service SID, not a group",
        ));
    }
    Ok(input.to_owned())
}

/// A protected DACL, with no inherited ACEs and no ambient/default grants.
pub(super) struct PipeSecurity(LocalAllocation);

impl PipeSecurity {
    pub(super) fn new(identities: &PipeIdentities) -> io::Result<Self> {
        let owner = identities
            .owner
            .as_deref()
            .map_or_else(String::new, |sid| format!("O:{sid}"));
        let sddl: Vec<u16> = format!(
            "{owner}D:P(A;;GA;;;{})(A;;GA;;;{})",
            identities.runtime, identities.execd,
        )
        .encode_utf16()
        .chain(Some(0))
        .collect();
        let mut descriptor = null_mut();
        // SAFETY: sddl is terminated and descriptor is writable output.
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
