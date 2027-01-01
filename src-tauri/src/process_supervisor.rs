use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

#[derive(Debug)]
pub struct SupervisedProcess {
    child: Child,
    #[cfg(windows)]
    job: Option<platform::JobHandle>,
}

impl SupervisedProcess {
    pub fn spawn(
        program: &Path,
        args: &[OsString],
        working_dir: &Path,
    ) -> std::io::Result<Self> {
        let mut command = Command::new(program);
        command.args(args).current_dir(working_dir).stdin(Stdio::null());
        // Core output goes to a rotating log in the app data dir when
        // MWRI_VPN_LOG_DIR is set; arguments (which may hold secrets)
        // are never logged.
        match core_log_file() {
            Some(file) => {
                let err_file = file.try_clone().ok();
                command.stdout(Stdio::from(file));
                match err_file {
                    Some(err_file) => { command.stderr(Stdio::from(err_file)); }
                    None => { command.stderr(Stdio::null()); }
                }
            }
            None => {
                command.stdout(Stdio::null()).stderr(Stdio::null());
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: cores must not flash a console window.
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn()?;
        #[cfg(windows)]
        let job = match platform::assign_to_kill_on_close_job(&child) {
            Ok(job) => Some(job),
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        };
        Ok(Self {
            child,
            #[cfg(windows)]
            job,
        })
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn exit_detail(&mut self) -> Option<String> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(format!("core exited with {status}")),
            Ok(None) => None,
            Err(err) => Some(format!("core status unavailable: {err}")),
        }
    }

    pub fn stop(&mut self) -> std::io::Result<()> {
        if self.is_running() {
            self.child.kill()?;
        }
        let _ = self.child.wait()?;
        #[cfg(windows)]
        {
            // Closing the job kills any grandchildren the core spawned.
            self.job.take();
        }
        Ok(())
    }
}

impl Drop for SupervisedProcess {
    fn drop(&mut self) {
        let _ = self.stop();
        #[cfg(windows)]
        {
            // Closing the job handle kills any remaining member processes.
            self.job.take();
        }
    }
}

/// `file_name` is the core's path relative to cores/, e.g. "warp-plus/warp-plus.exe".
pub fn resolve_core_path(explicit: Option<PathBuf>, file_name: &str) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return path.is_file().then_some(path);
    }
    if let Ok(dir) = std::env::var("MWRI_VPN_CORES_DIR") {
        for candidate in [
            PathBuf::from(&dir).join(file_name),
            PathBuf::from(&dir).join("cores").join(file_name),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for candidate in [
                dir.join("cores").join(file_name),
                dir.join(file_name),
                dir.join("../cores").join(file_name),
            ] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    #[derive(Debug)]
    pub struct JobHandle(HANDLE);

    // The handle is owned by this value and closed on drop; it only moves
    // inside the core Mutex, so sending it between threads is sound.
    unsafe impl Send for JobHandle {}

    impl Drop for JobHandle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    pub fn assign_to_kill_on_close_job(child: &Child) -> std::io::Result<JobHandle> {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let handle = JobHandle(job);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let process = child.as_raw_handle() as HANDLE;
            if AssignProcessToJobObject(job, process) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(handle)
        }
    }
}

fn core_log_file() -> Option<std::fs::File> {
    let dir = std::env::var_os("MWRI_VPN_LOG_DIR")?;
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("cores.log");
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 2 * 1024 * 1024 {
            let _ = std::fs::rename(&path, dir.join("cores.log.1"));
        }
    }
    std::fs::OpenOptions::new().create(true).append(true).open(path).ok()
}
