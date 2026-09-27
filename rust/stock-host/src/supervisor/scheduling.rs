//! The supervisor's own scheduling profile, raised to normal before any child
//! starts, because every child inherits it.
//!
//! The deployed stack starts from the Task Scheduler task `\STOCK Rust runner`,
//! whose settings carry the default `<Priority>7</Priority>`. A process started
//! that way runs at `BELOW_NORMAL_PRIORITY_CLASS`, memory priority 2 (low) and
//! I/O priority low (measured on the stack's processes, 2026-09-28), and every
//! service `stockctl` spawns inherits all three. At that profile the host
//! sample's `PRAGMA quick_check` — on the service loop, every resample and on
//! every connection change — reread `runtime.sqlite` from disk each time (its
//! pages are the first the memory manager repurposes) at starved I/O: 7~25 s of
//! loop per sample (`SHADOW_SLOW_STEP host_observe`), during which neither
//! service answered its execution peer (`EXECUTION_PIPE_CLOSED`, every ~20 s).
//!
//! Only ever raised to normal, never above, and only where lower: a deployment
//! that chose a higher class keeps it. A refusal is reported, not fatal — the
//! platform then runs as before, only slower.

/// One line describing what was found and what was set, for the start log.
pub fn normalize() -> String {
    imp::normalize()
}

#[cfg(not(windows))]
mod imp {
    pub fn normalize() -> String {
        serde_json::json!({"event": "STOCKCTL_SCHEDULING", "supported": false}).to_string()
    }
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::System::Threading::{
        ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass, GetProcessInformation,
        HIGH_PRIORITY_CLASS, MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_NORMAL,
        NORMAL_PRIORITY_CLASS, ProcessMemoryPriority, REALTIME_PRIORITY_CLASS, SetPriorityClass,
        SetProcessInformation,
    };

    /// `PROCESSINFOCLASS::ProcessIoPriority`; the value is `IO_PRIORITY_HINT`
    /// (0 very low, 1 low, 2 normal).
    const PROCESS_IO_PRIORITY: i32 = windows_sys::Wdk::System::Threading::ProcessIoPriority;
    const IO_PRIORITY_NORMAL: u32 = 2;

    // Not in windows-sys; documented in the WDK (`ntifs.h`).
    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn NtSetInformationProcess(
            process: windows_sys::Win32::Foundation::HANDLE,
            class: i32,
            information: *const core::ffi::c_void,
            length: u32,
        ) -> i32;
    }

    pub fn normalize() -> String {
        // SAFETY: the current-process pseudo-handle needs no closing; every
        // buffer below is a live local of the size passed with it.
        unsafe {
            let me = GetCurrentProcess();
            let class = GetPriorityClass(me);
            let at_least_normal = [
                NORMAL_PRIORITY_CLASS,
                ABOVE_NORMAL_PRIORITY_CLASS,
                HIGH_PRIORITY_CLASS,
                REALTIME_PRIORITY_CLASS,
            ]
            .contains(&class);
            let class_set = at_least_normal || SetPriorityClass(me, NORMAL_PRIORITY_CLASS) != 0;

            let mut memory = MEMORY_PRIORITY_INFORMATION { MemoryPriority: 0 };
            let size = size_of::<MEMORY_PRIORITY_INFORMATION>() as u32;
            let memory_read =
                GetProcessInformation(me, ProcessMemoryPriority, (&raw mut memory).cast(), size)
                    != 0;
            let memory_from = memory_read.then_some(memory.MemoryPriority);
            let memory_set = match memory_from {
                Some(value) if value >= MEMORY_PRIORITY_NORMAL => true,
                _ => {
                    let normal = MEMORY_PRIORITY_INFORMATION {
                        MemoryPriority: MEMORY_PRIORITY_NORMAL,
                    };
                    SetProcessInformation(
                        me,
                        ProcessMemoryPriority,
                        (&raw const normal).cast(),
                        size,
                    ) != 0
                }
            };

            let mut io = 0_u32;
            let io_read = windows_sys::Wdk::System::Threading::NtQueryInformationProcess(
                me,
                PROCESS_IO_PRIORITY,
                (&raw mut io).cast(),
                4,
                core::ptr::null_mut(),
            ) == 0;
            let io_from = io_read.then_some(io);
            let io_set = match io_from {
                Some(value) if value >= IO_PRIORITY_NORMAL => true,
                _ => {
                    let normal = IO_PRIORITY_NORMAL;
                    NtSetInformationProcess(me, PROCESS_IO_PRIORITY, (&raw const normal).cast(), 4)
                        == 0
                }
            };

            serde_json::json!({
                "event": "STOCKCTL_SCHEDULING",
                "from": {"priority_class": class, "memory_priority": memory_from, "io_priority": io_from},
                "normal": {"priority_class": class_set, "memory_priority": memory_set, "io_priority": io_set},
            })
            .to_string()
        }
    }
}
