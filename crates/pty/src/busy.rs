//! Does a pane run a command, or only an idle shell? Never blocks, never spawns a process.

use std::sync::Mutex;

use portable_pty::MasterPty;

const SHELLS: [&str; 8] = [
    "cmd",
    "powershell",
    "pwsh",
    "bash",
    "zsh",
    "fish",
    "sh",
    "nu",
];

/// One look at the living processes, shared by all panes asked at the same time.
pub struct Running {
    /// Parent ids of all living processes; None when the snapshot failed.
    #[cfg(windows)]
    parents: Option<std::collections::HashSet<u32>>,
}

impl Running {
    pub fn now() -> Self {
        Self {
            #[cfg(windows)]
            parents: parent_ids(),
        }
    }

    /// Whether the shell `pid` runs something; None when that is unknown.
    // shortcut: on Windows only child processes count, so shell built-ins (Start-Sleep, for /l)
    // read as idle; replace when shells report their commands (OSC 133).
    pub(crate) fn active(
        &self,
        pid: u32,
        master: &Mutex<Box<dyn MasterPty + Send>>,
    ) -> Option<bool> {
        #[cfg(windows)]
        {
            let _ = master;
            self.parents.as_ref().map(|p| p.contains(&pid))
        }
        #[cfg(not(windows))]
        {
            let master = master.lock().unwrap_or_else(|e| e.into_inner());
            let group = master.process_group_leader()?;
            Some(u32::try_from(group) != Ok(pid))
        }
    }
}

/// A shell without arguments. `asked` is the program asked for, None for the default shell,
/// which counts whatever its name.
pub(crate) fn is_shell(asked: Option<&str>, args: &[String]) -> bool {
    args.is_empty()
        && asked.is_none_or(|program| {
            let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
            let name = name.to_ascii_lowercase();
            SHELLS.contains(&name.strip_suffix(".exe").unwrap_or(&name))
        })
}

/// An ended child is never busy; unknown counts as busy.
pub(crate) fn busy(shell: bool, ended: bool, active: Option<bool>) -> bool {
    !ended && (!shell || active.unwrap_or(true))
}

#[cfg(windows)]
fn parent_ids() -> Option<std::collections::HashSet<u32>> {
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    // SAFETY: takes no pointers; the result is checked before use.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut parents = std::collections::HashSet::new();
    // SAFETY: the handle is open and entry is a writable PROCESSENTRY32W with dwSize set.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) };
    while more != 0 {
        parents.insert(entry.th32ParentProcessID);
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    // SAFETY: reads this thread's error code, set by the call that ended the loop.
    let complete = unsafe { GetLastError() } == ERROR_NO_MORE_FILES;
    // SAFETY: the handle came from CreateToolhelp32Snapshot and is closed only here.
    unsafe { CloseHandle(snapshot) };
    complete.then_some(parents)
}

#[cfg(test)]
mod tests {
    use super::{busy, is_shell};

    #[test]
    fn shell_table() {
        let yes = [
            "cmd",
            "CMD.EXE",
            "powershell",
            "PowerShell.exe",
            "pwsh",
            "bash",
            "zsh",
            "fish",
            "sh",
            "nu",
            "Nu.Exe",
            "/bin/sh",
            "/usr/local/bin/fish",
            "C:\\Windows\\System32\\cmd.exe",
            "C:/Program Files/Git/bin/bash.exe",
        ];
        let no = [
            "",
            "claude",
            "ssh",
            "bash5",
            "dash",
            "bash.cmd",
            "cmd.exe.bat",
            "sh.exe.exe",
            "/bin/",
            "C:\\bash\\node.exe",
        ];
        let arg = ["-c".to_string()];
        for (names, want) in [(&yes[..], true), (&no[..], false)] {
            for name in names {
                assert_eq!(is_shell(Some(name), &[]), want, "{name:?}");
                assert!(!is_shell(Some(name), &arg), "{name:?} with args");
            }
        }
        assert!(is_shell(None, &[]));
        assert!(!is_shell(None, &arg));
    }

    #[test]
    fn busy_table() {
        for active in [None, Some(false), Some(true)] {
            for shell in [false, true] {
                assert!(!busy(shell, true, active), "ended {shell} {active:?}");
            }
            assert!(busy(false, false, active), "program {active:?}");
            assert_eq!(
                busy(true, false, active),
                active != Some(false),
                "shell {active:?}"
            );
        }
    }
}
