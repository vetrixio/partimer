//! Finding an app process that does not hold the instance lock: a version from before
//! command-line control (0.1.6 or older), e.g. still running after an upgrade. Only Linux is
//! checked; elsewhere this finds nothing.

/// Process ids of other `partimer` processes of this user that are not command-line calls.
#[cfg(target_os = "linux")]
pub fn other_app_processes(is_cli_arg: impl Fn(&str) -> bool) -> Vec<u32> {
    let me = std::process::id();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in dir.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == me {
            continue;
        }
        // Unreadable for other users' processes, which use their own data folder anyway.
        let Ok(exe) = std::fs::read_link(entry.path().join("exe")) else {
            continue;
        };
        let name = exe
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // After an upgrade the old binary shows as "partimer (deleted)".
        if name.trim_end_matches(" (deleted)") != "partimer" {
            continue;
        }
        let cmdline = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
        let first_arg = cmdline
            .split(|b| *b == 0)
            .nth(1)
            .map(|a| String::from_utf8_lossy(a).into_owned());
        if first_arg.as_deref().is_some_and(&is_cli_arg) {
            continue;
        }
        out.push(pid);
    }
    out
}

#[cfg(not(target_os = "linux"))]
pub fn other_app_processes(_is_cli_arg: impl Fn(&str) -> bool) -> Vec<u32> {
    Vec::new()
}
