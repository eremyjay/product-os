use std::{
    mem::{size_of, zeroed},
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, Command},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Threading::{OpenThread, ResumeThread, CREATE_SUSPENDED, THREAD_SUSPEND_RESUME},
    },
};

pub(super) struct WindowsStitchJob {
    handle: HANDLE,
}

impl WindowsStitchJob {
    pub(super) fn create(memory_limit_mib: Option<u64>) -> Result<Self, String> {
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(last_error("could not create stitch process job"));
        }
        let job = Self { handle };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if let Some(memory_limit_mib) = memory_limit_mib {
            let memory_limit = memory_limit_mib
                .checked_mul(1024 * 1024)
                .and_then(|bytes| usize::try_from(bytes).ok())
                .ok_or_else(|| "check memory limit does not fit this platform".to_string())?;
            limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
            limits.JobMemoryLimit = memory_limit;
        }
        let configured = unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if configured == 0 {
            return Err(last_error("could not configure stitch process job"));
        }
        Ok(job)
    }

    pub(super) fn prepare_command(&mut self, command: &mut Command) {
        command.creation_flags(CREATE_SUSPENDED);
    }

    pub(super) fn attach_and_resume(&self, child: &Child) -> Result<(), String> {
        let process = child.as_raw_handle().cast();
        if unsafe { AssignProcessToJobObject(self.handle, process) } == 0 {
            return Err(last_error(
                "could not attach stitch command to its process job",
            ));
        }
        resume_initial_thread(child.id())
    }

    pub(super) fn terminate(&self) -> Result<(), String> {
        if unsafe { TerminateJobObject(self.handle, 1) } == 0 {
            Err(last_error("could not stop stitch process job"))
        } else {
            Ok(())
        }
    }
}

impl Drop for WindowsStitchJob {
    fn drop(&mut self) {
        unsafe {
            // The job's kill-on-close limit stops any remaining descendants.
            CloseHandle(self.handle);
        }
    }
}

fn resume_initial_thread(process_id: u32) -> Result<(), String> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(last_error("could not inspect stitch command threads"));
    }
    let result = (|| {
        let mut entry: THREADENTRY32 = unsafe { zeroed() };
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut found = false;
        let mut has_entry = unsafe { Thread32First(snapshot, &mut entry) } != 0;
        while has_entry {
            if entry.th32OwnerProcessID == process_id {
                let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
                if thread.is_null() {
                    return Err(last_error("could not open stitch command thread"));
                }
                let resumed = unsafe { ResumeThread(thread) };
                unsafe { CloseHandle(thread) };
                if resumed == u32::MAX {
                    return Err(last_error("could not resume stitch command"));
                }
                found = true;
                break;
            }
            entry.dwSize = size_of::<THREADENTRY32>() as u32;
            has_entry = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
        }
        if found {
            Ok(())
        } else {
            Err(format!(
                "could not find initial thread for stitch command process {process_id}"
            ))
        }
    })();
    unsafe { CloseHandle(snapshot) };
    result
}

fn last_error(context: &str) -> String {
    let code = unsafe { GetLastError() };
    format!(
        "{context}: {}",
        std::io::Error::from_raw_os_error(code as i32)
    )
}
