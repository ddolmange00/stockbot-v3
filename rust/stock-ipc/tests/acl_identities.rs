#![cfg(all(windows, feature = "named-pipe"))]

use std::ptr::{NonNull, null_mut};

use stock_ipc::Execution;
use stock_ipc::windows::{Endpoint, PipeIdentities};
use windows_sys::Win32::Foundation::{GENERIC_ALL, GetHandleInformation, HANDLE_FLAG_INHERIT};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetSecurityInfo, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, DACL_SECURITY_INFORMATION, GetAce,
    GetSecurityDescriptorControl, SE_DACL_PROTECTED,
};

#[path = "support/windows.rs"]
mod support;

const FRAME_TIMEOUT: i64 = 1_000_000_000;

fn sid_text(sid: *mut core::ffi::c_void) -> String {
    let mut text = null_mut();
    assert_ne!(unsafe { ConvertSidToStringSidW(sid, &mut text) }, 0);
    let _owned = support::LocalAllocation(NonNull::new(text.cast()).unwrap());
    let mut len = 0;
    unsafe {
        while *text.add(len) != 0 {
            len += 1;
        }
    }
    String::from_utf16(unsafe { std::slice::from_raw_parts(text, len) }).unwrap()
}

#[test]
fn identities_require_two_distinct_resolved_user_or_service_sids() {
    let user = support::current_user_sid().unwrap();
    let service = support::DEDICATED_SERVICE_SID;
    assert!(PipeIdentities::from_sids(&user, service).is_ok());
    // A separately resolved user account is also valid in the execd role.
    assert!(PipeIdentities::from_sids(service, &user).is_ok());
    assert!(PipeIdentities::from_sids(&user, &user).is_err());
    assert!(PipeIdentities::from_sids(service, service).is_err());

    for bad in [
        "",
        "S-1-nope",
        "SY",
        "LS",
        "NS",
        "s-1-5-18",
        "S-1-5-018",
        "S-1-5-19\0",
        "S-1-5-19)(A;;GA;;;S-1-1-0",
        "S-1-1-0",
        "S-1-5-7",
        "S-1-5-32-544",
        "S-1-5-32-545",
        "S-1-5-80-0",
        "S-1-5-80-1-2-3-4-5",
        "S-1-5-21-1111111111-2222222222-3333333333-4444",
    ] {
        assert!(PipeIdentities::from_sids(&user, bad).is_err(), "{bad:?}");
        assert!(PipeIdentities::from_sids(bad, service).is_err(), "{bad:?}");
    }
}

/// The live execd under the owner's same-principal release: one user on both ends; groups,
/// garbage and the shared built-in service accounts stay refused, and `from_sids` still
/// refuses one SID twice.
#[test]
fn a_same_principal_pipe_takes_one_user_and_nothing_shared() {
    let user = support::current_user_sid().unwrap();
    assert!(PipeIdentities::for_same_principal(&user).is_ok());
    assert!(PipeIdentities::from_sids(&user, &user).is_err());
    for bad in [
        "",
        "S-1-1-0",
        "S-1-5-32-544",
        "S-1-5-18",
        "S-1-5-19",
        "S-1-5-20",
    ] {
        assert!(PipeIdentities::for_same_principal(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn execd_rejects_each_shared_builtin_service_principal() {
    let user = support::current_user_sid().unwrap();
    for shared in ["S-1-5-18", "S-1-5-19", "S-1-5-20"] {
        // Resolution is valid; it is authorization for execd that must fail.
        assert!(PipeIdentities::from_sids(shared, &user).is_ok());
        for runtime in [user.as_str(), support::DEDICATED_SERVICE_SID] {
            let error = PipeIdentities::from_sids(runtime, shared).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{shared}");
            assert!(error.to_string().contains("dedicated Windows identity"));
        }
    }
}

#[tokio::test]
async fn installed_dacl_contains_only_explicit_runtime_and_execd_identities() {
    let user = support::current_user_sid().unwrap();
    let execd = support::DEDICATED_SERVICE_SID;
    let identities = PipeIdentities::from_sids(&user, execd).unwrap();
    let endpoint =
        Endpoint::<Execution>::new(&format!("acl-explicit-{}", std::process::id())).unwrap();
    let pipe = endpoint.bind(&identities, FRAME_TIMEOUT).unwrap();
    let handle = pipe.raw_handle().unwrap();

    let mut flags = 0;
    assert_ne!(unsafe { GetHandleInformation(handle, &mut flags) }, 0);
    assert_eq!(flags & HANDLE_FLAG_INHERIT, 0);

    let mut dacl = null_mut();
    let mut descriptor = null_mut();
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
    let descriptor = support::LocalAllocation(NonNull::new(descriptor).unwrap());
    assert!(!dacl.is_null(), "NULL DACL would authorize everybody");

    let mut control = 0;
    let mut revision = 0;
    assert_ne!(
        unsafe { GetSecurityDescriptorControl(descriptor.as_ptr(), &mut control, &mut revision) },
        0
    );
    assert_ne!(control & SE_DACL_PROTECTED, 0);

    let count = unsafe { (*dacl).AceCount };
    assert_eq!(count, 2, "no ambient, inherited, SYSTEM or broad trustee");
    let mut trustees = Vec::new();
    for index in 0..u32::from(count) {
        let mut ace = null_mut();
        assert_ne!(unsafe { GetAce(dacl, index, &mut ace) }, 0);
        let header = unsafe { &*ace.cast::<ACE_HEADER>() };
        assert_eq!(header.AceType, 0);
        assert_eq!(header.AceFlags, 0);
        let allowed = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
        assert!(allowed.Mask == GENERIC_ALL || allowed.Mask == 0x001f_01ff);
        let sid = std::ptr::addr_of!(allowed.SidStart).cast_mut().cast();
        trustees.push(sid_text(sid));
    }

    trustees.sort();
    let mut expected = vec![user, execd.to_owned()];
    expected.sort();
    assert_eq!(trustees, expected);
    assert!(!trustees.iter().any(|sid| {
        matches!(
            sid.as_str(),
            "S-1-1-0" | "S-1-5-7" | "S-1-5-18" | "S-1-5-19" | "S-1-5-20"
        )
    }));
}
