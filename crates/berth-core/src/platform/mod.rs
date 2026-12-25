//! PLATFORM ADAPTER: every OS service the crates (and the desktop) need,
//! behind one API.
//!
//! This module is where Windows, macOS and Linux differ, so the rest of the
//! tree does not have to. One implementation module per OS is picked at
//! compile time below — `windows.rs`, `macos.rs`, `linux.rs` (which also
//! stands in for any other unix), with `unix.rs` holding what macOS and Linux
//! share. Callers write `platform::copy_to_clipboard(..)`, never
//! `cfg(target_os = ..)`; a caller that has to behave differently branches
//! on a [`Capabilities`] field, which names *why* rather than *where*.
//!
//! Adding a concern: a facade function (or a `Capabilities` field) here,
//! then the same function in every implementation module. A target that
//! lacks one fails to compile on that target only — which is why CI builds
//! all three. Where an OS has no implementation yet, the function answers
//! "unsupported" (`None`, `false`, an `Err`) rather than panicking, so the
//! caller can hide the action.
//!
//! Adding a platform: one more implementation module and one more `cfg`
//! line below.
//!
//! Not everything per-OS lives here. Concerns big enough to own a module
//! already hide their OS split behind one API of their own, in the same
//! shape: `transport` (the DAEMON SOCKET), `paths` (the RUNTIME DIR, whose
//! names are load-bearing), and in `berth-daemon` the PTY layer, `launch`
//! and `lifecycle`.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

#[cfg(windows)]
#[path = "windows.rs"]
mod imp;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod imp;

#[cfg(all(unix, not(target_os = "macos")))]
#[path = "linux.rs"]
mod imp;

#[cfg(unix)]
mod unix;

#[cfg(any(unix, test))]
mod login_path;

/// The OS this binary was built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Windows,
    Macos,
    Linux,
}

pub const OS: Os = imp::OS;

/// What differs about this OS, named by consequence. Callers branch on
/// these, so a behaviour can be tested (and later switched) without an OS
/// in the condition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    /// The pseudo console answers a child's terminal queries (DSR, DA)
    /// itself, so a client's own answer arrives as a duplicate — ConPTY.
    pub pty_answers_terminal_queries: bool,
    /// The pseudo console keeps U+FE0F (VS16) in a cell of its own, so `⚠️`
    /// is two columns in the stream it repaints — ConPTY. A terminal that
    /// folds VS16 into the emoji draws every later glyph a column early.
    pub pty_gives_vs16_its_own_cell: bool,
    /// One directory may be spelled in any case (`D:\Repo` is `d:\repo`).
    pub paths_case_insensitive: bool,
}

pub const CAPABILITIES: Capabilities = imp::CAPABILITIES;

/// The OS's own home directory — `USERPROFILE` on Windows, `HOME` on unix.
/// Not [`crate::env::home_dir`], which honours a shell's `HOME` on Windows
/// too: this one is for data dirs that must not move with the shell.
pub fn profile_home() -> Option<PathBuf> {
    std::env::var_os(imp::PROFILE_HOME_VAR).map(PathBuf::from)
}

/// The variable [`profile_home`] reads, for error messages.
pub const PROFILE_HOME_VAR: &str = imp::PROFILE_HOME_VAR;

/// `cmd.no_window()` — chainable, platform-free at the call site.
///
/// On Windows a console child spawned from a process without a console
/// allocates a brand-new visible console — every git poll
/// and `gh` call flashed a window while the user browsed worktrees.
/// `CREATE_NO_WINDOW` runs the child with a console but no window, which is
/// exactly what a captured-output helper wants. Elsewhere this is a no-op.
///
/// Not for every spawn: `creation_flags` *replaces* the flag word, so a site
/// that needs other creation flags (the daemon auto-spawn's
/// `DETACHED_PROCESS`, see `detach` in `crates/berth/src/client.rs`) must
/// keep setting its own.
pub trait NoWindow {
    fn no_window(&mut self) -> &mut Self;
}

impl NoWindow for std::process::Command {
    fn no_window(&mut self) -> &mut Self {
        imp::no_window_std(self)
    }
}

impl NoWindow for tokio::process::Command {
    fn no_window(&mut self) -> &mut Self {
        imp::no_window_tokio(self)
    }
}

/// Open a file with whatever the OS associates with it. Spawns and returns;
/// nothing waits on the app.
pub fn open_path(path: &Path) -> io::Result<()> {
    imp::open_path(path)
}

/// Open a web address in the default browser. Spawns and returns. Unlike
/// `open_path`, no shell parses the address, so `&` in a query is kept.
pub fn open_url(url: &str) -> io::Result<()> {
    imp::open_url(url)
}

/// Resolve a program name the way a shell would: an explicit path is taken
/// as written when it is a file, a bare name is searched down `PATH`, and
/// on Windows either may be missing the extension, which `PATHEXT` supplies
/// (`CreateProcess` does none of this).
pub fn resolve_program(program: &str) -> Option<PathBuf> {
    imp::resolve_program(&expand_home(program, std::env::home_dir().as_deref()))
}

fn expand_home(program: &str, home: Option<&Path>) -> String {
    let rest = program
        .strip_prefix("~/")
        .or_else(|| program.strip_prefix("~\\"));
    match (rest, home) {
        (Some(rest), Some(home)) => home.join(rest).display().to_string(),
        _ => program.to_string(),
    }
}

/// Suffixes an executable file may carry, most likely first: `[""]` on
/// unix, `.exe`/`.cmd`/`.bat` on Windows.
pub const EXECUTABLE_SUFFIXES: &[&str] = imp::EXECUTABLE_SUFFIXES;

/// Physical memory installed on this machine, bytes.
pub fn system_total_bytes() -> Option<u64> {
    imp::system_total_bytes()
}

pub fn os_version() -> Option<String> {
    imp::os_version()
}

/// Every process on the machine as `pid ppid rss-in-KB cpu-ms`, one per
/// line, where `cpu-ms` is that process's cumulative CPU time since it
/// started. A platform that cannot answer `cpu-ms` may leave the column off.
///
/// Text on purpose: the parser (the daemon's `metrics`) is the tested part
/// and takes nothing else, so a platform only says how it enumerates.
pub fn process_table() -> String {
    imp::process_table()
}

/// Does `pid` have any child process? A failed probe answers `true` —
/// callers reap on `false`, and must never reap what they cannot inspect.
pub fn has_child_processes(pid: u32) -> bool {
    imp::has_child_processes(pid)
}

/// Kill `pid` and everything under it. On unix that is the process group
/// `pid` leads, so the child must have been spawned as a group leader.
pub fn kill_process_tree(pid: u32) -> Result<(), String> {
    imp::kill_process_tree(pid)
}

pub fn lower_priority(pid: u32) -> Result<(), String> {
    imp::lower_priority(pid)
}

pub fn lead_process_tree(command: &mut tokio::process::Command) -> &mut tokio::process::Command {
    imp::lead_process_tree(command)
}

/// Create `link` pointing at `target`. Windows picks a file or a directory
/// symlink at creation time, settled by what `kind_of` is (followed).
pub fn symlink(target: &Path, link: &Path, kind_of: &Path) -> io::Result<()> {
    imp::symlink(target, link, kind_of)
}

pub fn link_dir(target: &Path, link: &Path) -> io::Result<()> {
    imp::link_dir(target, link)
}

pub fn unlink_dir(link: &Path) -> io::Result<()> {
    imp::unlink_dir(link)
}

/// Is this entry a link — a symlink, or on Windows any reparse point (a
/// junction included)?
pub fn is_link(meta: &std::fs::Metadata) -> bool {
    imp::is_link(meta)
}

/// `\\?\C:\x` → `C:\x`: the verbatim form only the Win32 file APIs read.
/// Identity elsewhere.
pub fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    imp::strip_verbatim_prefix(path)
}

/// Resolve when the OS asks this process to stop: SIGTERM or SIGINT on
/// unix; Ctrl+C, Ctrl+Break, console close or shutdown on Windows.
pub async fn termination_signal() {
    imp::termination_signal().await
}

/// Create files through `options` readable by this user only (mode 0600).
/// Windows relies on the profile's inherited ACL instead.
pub fn owner_only(options: &mut std::fs::OpenOptions) {
    imp::owner_only(options)
}

/// Narrow an open file to this user (mode 0600), whatever it was created
/// with. A no-op on Windows.
pub fn restrict_to_owner(file: &std::fs::File) -> io::Result<()> {
    imp::restrict_to_owner(file)
}

pub fn make_executable(path: &Path) -> io::Result<()> {
    imp::make_executable(path)
}

/// The `PATH` a login shell would give a program, for a process that was
/// not started from one (an app launched from the Dock or Finder inherits
/// `launchd`'s minimal `PATH`, one started from a `.desktop` file the
/// session's). The login shell's directories come first, then the
/// inherited ones it lacks. `None` means keep the inherited one: the shell
/// did not answer within a few seconds, and always on Windows, where
/// `PATH` lives in the registry and every process reads the same.
///
/// Costs one interactive login shell start, so call it once, before the
/// process has threads that read the environment.
pub fn login_shell_path() -> Option<OsString> {
    imp::login_shell_path()
}

/// The user's login shell: `$SHELL`, else the account's shell, else the
/// OS default (`/bin/zsh` on macOS, `/bin/bash` on Linux). `None` on
/// Windows, where nothing is launched through one.
pub fn login_shell() -> Option<String> {
    imp::login_shell()
}

/// A POSIX `sh` to run a hook's command line with `-c`: `/bin/sh` on unix,
/// Git for Windows' `bash.exe` on Windows, found beside the `git` on
/// `PATH`. Not `sh` from `PATH` there, which can be the WSL launcher.
/// `None` when there is none, and the hook is skipped.
pub fn posix_shell() -> Option<PathBuf> {
    imp::posix_shell()
}

pub fn container_runtime(names: &[&str]) -> Option<PathBuf> {
    imp::container_runtime(names)
}

pub fn container_user() -> Option<String> {
    imp::container_user()
}

/// `-l` login, `-i` interactive, `-c` take the command line: between them
/// a command sees the profile and rc files a terminal tab would.
pub const LOGIN_SHELL_ARGS: [&str; 3] = ["-l", "-i", "-c"];

const TEXT_EXTENSIONS: &[&str] = &[
    "md",
    "markdown",
    "mdx",
    "mmd",
    "mermaid",
    "txt",
    "log",
    "json",
    "jsonc",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "env",
    "csv",
    "tsv",
    "xml",
    "ts",
    "tsx",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "vue",
    "svelte",
    "css",
    "scss",
    "less",
    "rs",
    "go",
    "py",
    "rb",
    "java",
    "kt",
    "c",
    "h",
    "cpp",
    "hpp",
    "cs",
    "sql",
    "graphql",
    "proto",
    "gradle",
    "lock",
    "gitignore",
];

const TEXT_NAMES: &[&str] = &["dockerfile", "makefile"];

pub fn wants_text_editor(path: &Path, line: Option<u32>) -> bool {
    if line.is_some() {
        return true;
    }
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !extension.is_empty() {
        return TEXT_EXTENSIONS.contains(&extension.as_str());
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let name = name.trim_start_matches('.');
    TEXT_NAMES.contains(&name) || TEXT_EXTENSIONS.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn priority_of(pid: u32) -> u32 {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetPriorityClass, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            let class = GetPriorityClass(process);
            CloseHandle(process);
            class
        }
    }

    #[cfg(windows)]
    const LOWERED: u32 = windows_sys::Win32::System::Threading::BELOW_NORMAL_PRIORITY_CLASS;

    #[cfg(unix)]
    fn priority_of(pid: u32) -> i32 {
        unsafe { libc::getpriority(libc::PRIO_PROCESS, pid as libc::id_t) }
    }

    #[cfg(unix)]
    const LOWERED: i32 = 10;

    #[test]
    fn a_lowered_process_runs_below_normal() {
        let mut child = if cfg!(windows) {
            std::process::Command::new("ping")
                .args(["-n", "30", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .spawn()
        } else {
            std::process::Command::new("sleep").arg("30").spawn()
        }
        .unwrap();
        lower_priority(child.id()).unwrap();
        let class = priority_of(child.id());
        child.kill().unwrap();
        let _ = child.wait();
        assert_eq!(class, LOWERED);
    }

    #[test]
    fn this_machine_reports_plausible_memory() {
        let total = system_total_bytes();
        assert!(
            total.is_some_and(|b| b > 64 * 1024 * 1024),
            "the machine has RAM: {total:?}"
        );
    }

    #[test]
    fn a_leading_tilde_is_the_home_dir() {
        let home = Path::new("/home/me");
        assert_eq!(
            expand_home("~/.grok/bin/agent.exe", Some(home)),
            home.join(".grok/bin/agent.exe").display().to_string()
        );
        assert_eq!(
            expand_home("~\\bin\\a.exe", Some(home)),
            home.join("bin\\a.exe").display().to_string()
        );
        assert_eq!(expand_home("~user/x", Some(home)), "~user/x");
        assert_eq!(expand_home("agent", Some(home)), "agent");
        assert_eq!(expand_home("~/x", None), "~/x");
    }

    /// The process table names this process with its parent, in the text
    /// shape the daemon's parser reads.
    #[test]
    fn the_process_table_lists_this_process() {
        let me = std::process::id().to_string();
        let table = process_table();
        assert!(
            table.lines().any(|line| {
                let cols: Vec<&str> = line.split_whitespace().collect();
                cols.len() >= 3 && cols[0] == me
            }),
            "pid {me} missing from the table"
        );
    }

    #[test]
    fn a_dir_link_reads_through_and_removes_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("read checkout");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("a.txt"), "x").unwrap();
        let link = tmp.path().join("entry");
        let forward = PathBuf::from(target.to_string_lossy().replace('\\', "/"));
        link_dir(&forward, &link).unwrap();

        assert!(is_link(&std::fs::symlink_metadata(&link).unwrap()));
        assert_eq!(std::fs::read_to_string(link.join("a.txt")).unwrap(), "x");
        unlink_dir(&link).unwrap();
        assert!(!link.exists());
        assert!(target.join("a.txt").exists());
    }

    #[test]
    fn wants_text_editor_sends_only_text_files() {
        for text in [
            "a/README.md",
            "a/main.rs",
            "a/Dockerfile",
            "a/Makefile",
            "a/.gitignore",
            "a/.env",
            "a/Cargo.lock",
            "a/App.VUE",
        ] {
            assert!(wants_text_editor(Path::new(text), None), "{text}");
        }
        for other in [
            "a/index.html",
            "a/page.htm",
            "a/doc.pdf",
            "a/shot.png",
            "a/archive.zip",
            "a/README",
        ] {
            assert!(!wants_text_editor(Path::new(other), None), "{other}");
        }
    }

    #[test]
    fn wants_text_editor_follows_a_requested_line() {
        assert!(wants_text_editor(Path::new("a/index.html"), Some(3)));
    }
}
