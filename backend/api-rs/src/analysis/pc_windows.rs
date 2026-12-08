//! Each calculation and its descendants share a bounded Windows job.
use std::{os::windows::io::AsRawHandle, process::Child};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    },
};
pub(super) struct Job(HANDLE);
impl Job {
    pub fn new() -> Result<Self, String> {
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let job = Self(handle);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_JOB_MEMORY;
        limits.JobMemoryLimit = 2 * 1024 * 1024 * 1024;
        let ok = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const _,
                std::mem::size_of_val(&limits) as u32,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(job)
    }
    pub fn terminate(&self) {
        unsafe {
            TerminateJobObject(self.0, 1);
        }
    }
    pub fn attach(&self, child: &Child) -> Result<(), String> {
        if unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle()) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};

    #[test]
    fn calculation_helper() {
        let Ok(root) = std::env::var("AIR_EDA_PC_JOB_TEST_ROOT") else {
            return;
        };
        super::super::pc_app::await_solver_gate().unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "analysis::pc_windows::tests::descendant_helper"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        fs::write(
            PathBuf::from(root).join("descendant"),
            child.id().to_string(),
        )
        .unwrap();
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    #[test]
    fn descendant_helper() {
        if std::env::var_os("AIR_EDA_PC_JOB_TEST_ROOT").is_none() {
            return;
        }
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    #[test]
    fn closing_job_terminates_calculation_and_descendants() {
        let root = std::env::temp_dir().join(format!("air-job-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let gate = root.join("ready");
        let _ = fs::remove_file(&gate);
        let job = Job::new().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "analysis::pc_windows::tests::calculation_helper"])
            .env("AIR_EDA_PC_JOB_TEST_ROOT", &root)
            .env("AIR_EDA_PC_JOB_GATE", &gate)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        job.attach(&child).unwrap();
        fs::write(gate, b"ready").unwrap();
        let start = Instant::now();
        let pid = loop {
            if let Some(pid) = fs::read_to_string(root.join("descendant"))
                .ok()
                .and_then(|s| s.parse::<u32>().ok())
            {
                break pid;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "Descendant did not start: {:?}",
                child.try_wait()
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        // SYNCHRONIZE access only: wait for the actual process handle, not a recycled PID.
        let descendant = unsafe { OpenProcess(0x0010_0000, 0, pid) };
        assert!(!descendant.is_null());
        assert!(child.try_wait().unwrap().is_none());
        assert_eq!(unsafe { WaitForSingleObject(descendant, 0) }, 258); // WAIT_TIMEOUT
        drop(job);
        assert_eq!(unsafe { WaitForSingleObject(descendant, 5000) }, 0); // WAIT_OBJECT_0
        assert_eq!(
            unsafe { WaitForSingleObject(child.as_raw_handle(), 5000) },
            0
        );
        unsafe {
            CloseHandle(descendant);
        }
        // KILL_ON_JOB_CLOSE guarantees termination, not a nonzero exit code.
        child.wait().unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
