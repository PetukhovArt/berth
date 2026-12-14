use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSetupItem {
    pub id: String,
    pub ready: bool,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSetupStatus {
    pub supported: bool,
    pub platform_supported: bool,
    pub working_copy: bool,
    pub can_install: bool,
    pub rebuilding: bool,
    pub items: Vec<VoiceSetupItem>,
}

pub async fn status() -> VoiceSetupStatus {
    tauri::async_runtime::spawn_blocking(detect)
        .await
        .unwrap_or_else(|_| VoiceSetupStatus {
            supported: cfg!(all(feature = "voice", any(windows, target_os = "macos"))),
            platform_supported: cfg!(any(windows, target_os = "macos")),
            working_copy: false,
            can_install: false,
            rebuilding: false,
            items: Vec::new(),
        })
}

pub async fn install() -> Result<VoiceSetupStatus, String> {
    tauri::async_runtime::spawn_blocking(run_install)
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(windows)]
mod platform_setup {
    use std::path::PathBuf;
    use std::process::Command;

    use berth_core::platform::NoWindow;

    use super::{VoiceSetupItem, VoiceSetupStatus};

    const CPP_COMPONENT: &str = "Microsoft.VisualStudio.Component.VC.Tools.x86.x64";

    fn hidden(program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.no_window();
        cmd
    }

    fn first_line(mut cmd: Command) -> Option<String> {
        let out = cmd.output().ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_owned)
    }

    fn cmake_in_path() -> Option<PathBuf> {
        let mut cmd = hidden("where.exe");
        cmd.arg("cmake");
        first_line(cmd).map(PathBuf::from)
    }

    fn find_cmake() -> Option<PathBuf> {
        if let Some(found) = cmake_in_path() {
            return Some(found);
        }
        for candidate in [
            r"C:\Program Files\CMake\bin\cmake.exe",
            r"C:\Program Files (x86)\CMake\bin\cmake.exe",
        ] {
            let path = PathBuf::from(candidate);
            if path.is_file() {
                return Some(path);
            }
        }
        None
    }

    fn vs_installer_dir() -> Option<PathBuf> {
        let base = std::env::var_os("ProgramFiles(x86)")?;
        let dir = PathBuf::from(base).join(r"Microsoft Visual Studio\Installer");
        dir.is_dir().then_some(dir)
    }

    fn vswhere(args: &[&str]) -> Option<String> {
        let exe = vs_installer_dir()?.join("vswhere.exe");
        if !exe.is_file() {
            return None;
        }
        let mut cmd = Command::new(exe);
        cmd.no_window();
        cmd.args(args);
        first_line(cmd)
    }

    fn find_cpp_vs() -> Option<String> {
        vswhere(&[
            "-latest",
            "-products",
            "*",
            "-requires",
            CPP_COMPONENT,
            "-property",
            "installationPath",
        ])
    }

    fn find_any_vs() -> Option<String> {
        vswhere(&["-latest", "-products", "*", "-property", "installationPath"])
    }

    pub(super) fn detect() -> VoiceSetupStatus {
        let supported = cfg!(feature = "voice");
        let working_copy = crate::working_copy::can_rebuild();
        let cmake = find_cmake();
        let msvc = find_cpp_vs();
        let items = vec![
            VoiceSetupItem {
                id: "cmake".to_owned(),
                ready: cmake.is_some(),
                detail: cmake.map(|p| p.display().to_string()),
            },
            VoiceSetupItem {
                id: "msvc".to_owned(),
                ready: msvc.is_some(),
                detail: msvc,
            },
            VoiceSetupItem {
                id: "engine".to_owned(),
                ready: supported,
                detail: None,
            },
        ];
        VoiceSetupStatus {
            supported,
            platform_supported: true,
            working_copy,
            can_install: !supported && working_copy,
            rebuilding: false,
            items,
        }
    }

    fn run_checked(mut cmd: Command, label: &str) -> Result<(), String> {
        let out = cmd.output().map_err(|error| {
            crate::host_text!("voiceSetupCommandFailed", command = label, error = error)
        })?;
        if out.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            out.status.to_string()
        };
        Err(crate::host_text!(
            "voiceSetupCommandFailed",
            command = label,
            error = detail
        ))
    }

    fn ensure_cmake_in_user_path(dir: &std::path::Path) {
        let dir_str = dir.to_string_lossy().replace('\'', "''");
        let script = format!(
            "$p = [Environment]::GetEnvironmentVariable('Path', 'User'); \
             if ($p -notlike '*{dir_str}*') {{ \
               [Environment]::SetEnvironmentVariable('Path', \"$p;{dir_str}\", 'User') \
             }}"
        );
        let mut cmd = hidden("powershell");
        cmd.args(["-NoProfile", "-Command", &script]);
        let _ = cmd.status();
    }

    fn install_cmake() -> Result<(), String> {
        let mut cmd = hidden("winget");
        cmd.args([
            "install",
            "-e",
            "--id",
            "Kitware.CMake",
            "--accept-package-agreements",
            "--accept-source-agreements",
        ]);
        run_checked(cmd, "winget install Kitware.CMake")
    }

    fn install_msvc() -> Result<(), String> {
        if let (Some(vs_path), Some(installer_dir)) = (find_any_vs(), vs_installer_dir()) {
            let setup = installer_dir.join("setup.exe");
            if setup.is_file() {
                let setup_str = setup.to_string_lossy().replace('\'', "''");
                let vs_str = vs_path.replace('\'', "''");
                let ps = format!(
                    "$p = Start-Process -FilePath '{setup_str}' \
                     -ArgumentList 'modify','--installPath','\"{vs_str}\"','--add','{CPP_COMPONENT}','--passive','--norestart' \
                     -Verb RunAs -Wait -PassThru; exit $p.ExitCode"
                );
                let mut cmd = hidden("powershell");
                cmd.args(["-NoProfile", "-Command", &ps]);
                return run_checked(cmd, "Visual Studio Installer");
            }
        }
        let mut cmd = hidden("winget");
        cmd.args([
            "install",
            "-e",
            "--id",
            "Microsoft.VisualStudio.2022.BuildTools",
            "--override",
            "--add Microsoft.VisualStudio.Component.VC.Tools.x86.x64 --add Microsoft.VisualStudio.Component.Windows11SDK.22621 --passive --norestart",
            "--accept-package-agreements",
            "--accept-source-agreements",
        ]);
        run_checked(cmd, "winget install Visual Studio Build Tools")
    }

    pub(super) fn run_install() -> Result<VoiceSetupStatus, String> {
        if find_cmake().is_none() {
            install_cmake()?;
        }
        if cmake_in_path().is_none() {
            if let Some(cmake) = find_cmake() {
                if let Some(dir) = cmake.parent() {
                    ensure_cmake_in_user_path(dir);
                }
            }
        }
        if find_cpp_vs().is_none() {
            install_msvc()?;
        }
        let mut next = detect();
        if !next.supported && next.working_copy {
            let ready = next
                .items
                .iter()
                .filter(|item| item.id != "engine")
                .all(|item| item.ready);
            if !ready {
                return Err(crate::host_text!("voiceSetupMissingPrereqs"));
            }
            crate::working_copy::app_update_start_force()?;
            next.rebuilding = true;
        }
        Ok(next)
    }
}

#[cfg(target_os = "macos")]
mod platform_setup {
    use std::path::PathBuf;
    use std::process::Command;

    use super::{VoiceSetupItem, VoiceSetupStatus};

    fn find_cmake() -> Option<PathBuf> {
        if let Ok(out) = Command::new("which").arg("cmake").output() {
            if out.status.success() {
                if let Some(line) = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                {
                    return Some(PathBuf::from(line));
                }
            }
        }
        for candidate in ["/opt/homebrew/bin/cmake", "/usr/local/bin/cmake"] {
            let path = PathBuf::from(candidate);
            if path.is_file() {
                return Some(path);
            }
        }
        None
    }

    fn find_xcode() -> Option<String> {
        let out = Command::new("xcode-select").arg("-p").output().ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_owned)
    }

    pub(super) fn detect() -> VoiceSetupStatus {
        let supported = cfg!(feature = "voice");
        let working_copy = crate::working_copy::can_rebuild();
        let cmake = find_cmake();
        let xcode = find_xcode();
        let items = vec![
            VoiceSetupItem {
                id: "cmake".to_owned(),
                ready: cmake.is_some(),
                detail: cmake.map(|p| p.display().to_string()),
            },
            VoiceSetupItem {
                id: "xcode".to_owned(),
                ready: xcode.is_some(),
                detail: xcode,
            },
            VoiceSetupItem {
                id: "engine".to_owned(),
                ready: supported,
                detail: None,
            },
        ];
        VoiceSetupStatus {
            supported,
            platform_supported: true,
            working_copy,
            can_install: !supported && working_copy,
            rebuilding: false,
            items,
        }
    }

    pub(super) fn run_install() -> Result<VoiceSetupStatus, String> {
        if find_xcode().is_none() {
            let _ = Command::new("xcode-select").arg("--install").spawn();
            return Err(crate::host_text!("voiceSetupXcodePrompt"));
        }
        if find_cmake().is_none() {
            let out = Command::new("brew")
                .args(["install", "cmake"])
                .output()
                .map_err(|error| {
                    crate::host_text!(
                        "voiceSetupCommandFailed",
                        command = "brew install cmake",
                        error = error
                    )
                })?;
            if !out.status.success() {
                return Err(crate::host_text!(
                    "voiceSetupCommandFailed",
                    command = "brew install cmake",
                    error = String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
        }
        let mut next = detect();
        if !next.supported && next.working_copy {
            crate::working_copy::app_update_start_force()?;
            next.rebuilding = true;
        }
        Ok(next)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform_setup {
    use super::VoiceSetupStatus;

    pub(super) fn detect() -> VoiceSetupStatus {
        VoiceSetupStatus {
            supported: false,
            platform_supported: false,
            working_copy: false,
            can_install: false,
            rebuilding: false,
            items: Vec::new(),
        }
    }

    pub(super) fn run_install() -> Result<VoiceSetupStatus, String> {
        Err(crate::platform::unsupported())
    }
}

use platform_setup::{detect, run_install};
