//! Close the spawn/Job-assignment window for an owned ACP factory role.
//! Other ACP launches and ConPTY keep their existing process creation paths.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use tokio::process::{Child, Command};
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::Threading::{
    GetProcessIdOfThread, OpenThread, ResumeThread, CREATE_NO_WINDOW, CREATE_SUSPENDED,
    THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
};

use crate::pty::kill::ProcessGroup;

pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Option<ProcessGroup>)> {
    // Command's setter replaces the flags, including those from no_window().
    command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    let mut child = command.spawn()?;
    let result = (|| {
        let pid = child.id().ok_or_else(|| io::Error::other("no child PID"))?;
        // The child's handle is still owned and its primary thread has not
        // been resumed. The Job handle is noninheritable; the child and its
        // children are managed without inheriting the ability to keep it open.
        let group = unsafe { ProcessGroup::claim_suspended(pid) };
        resume_primary(pid)?;
        // A host whose policy prevents joining the Job can still run an
        // ordinary role; it cannot hand that role to another writer.
        Ok(group.supports_fence().then_some(group))
    })();
    match result {
        Ok(group) => Ok((child, group)),
        Err(error) => {
            let _ = child.start_kill();
            Err(error)
        }
    }
}

fn resume_primary(pid: u32) -> io::Result<()> {
    let thread_id = suspended_thread_id(pid)?;
    // SAFETY: OpenThread returns a handle owned here. Check that the opened
    // thread still belongs to the exact child held by this caller.
    unsafe {
        let thread = OpenThread(
            THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
            0,
            thread_id,
        );
        if thread.is_null() {
            return Err(io::Error::last_os_error());
        }
        let thread = OwnedHandle::from_raw_handle(thread);
        if GetProcessIdOfThread(thread.as_raw_handle()) != pid {
            return Err(io::Error::other(
                "the suspended thread does not belong to this child",
            ));
        }
        match ResumeThread(thread.as_raw_handle()) {
            1 => Ok(()),
            u32::MAX => Err(io::Error::last_os_error()),
            _ => Err(io::Error::other(
                "the child's initial suspend count was not one",
            )),
        }
    }
}

fn suspended_thread_id(pid: u32) -> io::Result<u32> {
    // A just-created suspended process has precisely one thread. Never
    // resume an arbitrary member of a process with more than one thread.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = OwnedHandle::from_raw_handle(snapshot);
        let size = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut entry = THREADENTRY32 {
            dwSize: size,
            ..std::mem::zeroed()
        };
        if Thread32First(snapshot.as_raw_handle(), &mut entry) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut found = None;
        loop {
            // Toolhelp may shorten the returned structure on an old OS.
            if entry.dwSize
                >= (std::mem::offset_of!(THREADENTRY32, th32OwnerProcessID)
                    + std::mem::size_of::<u32>()) as u32
                && entry.th32OwnerProcessID == pid
                && found.replace(entry.th32ThreadID).is_some()
            {
                return Err(io::Error::other(
                    "the suspended child has more than one thread",
                ));
            }
            entry.dwSize = size;
            if Thread32Next(snapshot.as_raw_handle(), &mut entry) == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
                    return Err(error);
                }
                break;
            }
        }
        found.ok_or_else(|| io::Error::other("no thread found for the suspended child"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::Path, process::Stdio, time::Duration};

    fn test_name(name: &str) -> String {
        let (_, module) = module_path!().split_once("::").unwrap();
        format!("{module}::{name}")
    }

    fn fixture(name: &str, marker: &Path) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--ignored", "--exact", name]);
        command.env("BERTH_JOB_FIXTURE_MARKER", marker);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command.kill_on_drop(true);
        command
    }

    async fn wait_for_file(path: &Path) {
        tokio::time::timeout(Duration::from_secs(8), async {
            while !path.is_file() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("no Windows descendant marker");
    }

    fn write_marker(path: &Path, pid: u32) {
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, pid.to_string()).unwrap();
        std::fs::rename(temporary, path).unwrap();
    }

    #[test]
    #[ignore = "subprocess fixture for the Windows Job test"]
    fn spawn_early_descendant() {
        let Some(marker) = std::env::var_os("BERTH_JOB_FIXTURE_MARKER") else {
            return;
        };
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                &test_name("write_descendant_marker"),
            ])
            .env("BERTH_JOB_FIXTURE_MARKER", marker)
            .spawn()
            .unwrap();
        let _ = child.wait();
    }

    #[test]
    #[ignore = "subprocess fixture for the Windows Job test"]
    fn write_descendant_marker() {
        let Some(marker) = std::env::var_os("BERTH_JOB_FIXTURE_MARKER") else {
            return;
        };
        write_marker(Path::new(&marker), std::process::id());
        // Even a failed test cannot leave this helper behind indefinitely.
        std::thread::sleep(Duration::from_secs(20));
    }

    #[tokio::test]
    async fn a_descendant_launched_immediately_is_in_the_same_job_and_stops_before_handoff() {
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("descendant");
        let name = test_name("spawn_early_descendant");
        let (mut child, group) = spawn(&mut fixture(&name, &marker)).unwrap();
        let group = group.expect("test runner must permit a Job for a suspended child");
        wait_for_file(&marker).await;
        let descendant = std::fs::read_to_string(&marker).unwrap().parse().unwrap();
        // Console helpers may also be in the Job; prove membership of the
        // actual worker and descendant rather than imposing a process count.
        assert!(group.contains_role_process(child.id().unwrap()).unwrap());
        assert!(group.contains_role_process(descendant).unwrap());
        assert!(group.fence().await);
        assert_eq!(group.active_role_processes(), Some(0));
        tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    #[ignore = "subprocess fixture for abrupt Job-owner termination"]
    async fn hold_a_job_in_a_separate_process() {
        let Some(dir) = std::env::var_os("BERTH_JOB_FIXTURE_MARKER") else {
            return;
        };
        let dir = Path::new(&dir);
        let marker = dir.join("descendant");
        let (child, group) =
            spawn(&mut fixture(&test_name("spawn_early_descendant"), &marker)).unwrap();
        let group = group.expect("test runner must permit a Job for a suspended child");
        wait_for_file(&marker).await;
        let descendant = std::fs::read_to_string(&marker).unwrap().parse().unwrap();
        // Console helpers may also be in the Job; prove membership of the
        // actual worker and descendant rather than imposing a process count.
        assert!(group.contains_role_process(child.id().unwrap()).unwrap());
        assert!(group.contains_role_process(descendant).unwrap());
        write_marker(&dir.join("worker"), child.id().unwrap());

        tokio::time::sleep(Duration::from_secs(20)).await;
        drop((child, group));
    }

    #[tokio::test]
    async fn abrupt_owner_exit_closes_the_job_and_stops_both_role_processes() {
        use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
        let tmp = tempfile::tempdir().unwrap();
        let mut owner = fixture(&test_name("hold_a_job_in_a_separate_process"), tmp.path())
            .spawn()
            .unwrap();
        wait_for_file(&tmp.path().join("worker")).await;
        let handles = ["worker", "descendant"].map(|file| {
            let pid = std::fs::read_to_string(tmp.path().join(file))
                .unwrap()
                .parse()
                .unwrap();
            unsafe {
                let handle = OpenProcess(SYNCHRONIZE, 0, pid);
                assert!(!handle.is_null());
                let handle = OwnedHandle::from_raw_handle(handle);
                assert_eq!(WaitForSingleObject(handle.as_raw_handle(), 0), WAIT_TIMEOUT);
                handle
            }
        });

        owner.kill().await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if handles.iter().all(|handle| unsafe {
                    WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_OBJECT_0
                }) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("a role process survived its Job owner");
    }
}
