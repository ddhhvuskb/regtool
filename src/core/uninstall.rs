//! Force-uninstall planning: command preparation and the two modes the
//! user chooses between. Execution lives in `service_uninstall` so the
//! read-only guard, backup and journal invariants hold there too.
use super::apps::{InstalledApp, TraceItem};
use super::model::ValueData;
use serde::{Deserialize, Serialize};

/// A) uninstall + restore changed config to its pre-change/default state.
/// B) uninstall only; leave every other setting untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UninstallMode {
    RestoreDefault,
    KeepConfig,
}

/// One value to put back in mode A, recovered from this tool's journal
/// (the earliest recorded "before" state). Without a journal record
/// there is no honest "default" to restore — the plan then carries
/// none and the report says so.
#[derive(Clone, Debug)]
pub struct RestoreEntry {
    pub path: String,
    pub name: String,
    pub before: Option<ValueData>,
}

#[derive(Clone, Debug)]
pub struct UninstallPlan {
    pub app: InstalledApp,
    pub mode: UninstallMode,
    /// Traces the user individually checked for cleanup. Nothing outside
    /// this list is ever deleted.
    pub cleanup: Vec<TraceItem>,
    pub restore: Vec<RestoreEntry>,
}

/// Append vendor-typical silent switches when the command has none.
/// Best effort by design: unknown installers keep their GUI, and the
/// report shows the exact command that ran.
pub fn silent_command(app: &InstalledApp) -> String {
    let cmd = app.command().to_string();
    if cmd.is_empty() {
        return cmd;
    }
    let lower = cmd.to_lowercase();
    // MSI: /I{GUID} installs/repairs; uninstall is /X{GUID} /quiet.
    if lower.contains("msiexec") {
        let mut out = cmd.clone();
        if let Some(pos) = lower.find("/i{") {
            out.replace_range(pos..pos + 2, "/X");
        } else if lower.contains("/i ") || lower.ends_with("/i") {
            out = out.replacen("/I", "/X", 1).replacen("/i", "/X", 1);
        }
        if !lower.contains("/quiet") && !lower.contains("/qn") {
            out.push_str(" /quiet /norestart");
        }
        return out;
    }
    let already_silent = ["/s", "/silent", "/verysilent", "/quiet", "-s", "--silent"]
        .iter()
        .any(|flag| {
            lower
                .split_whitespace()
                .any(|tok| tok.trim_matches('"') == *flag)
        });
    if already_silent || !app.quiet_uninstall_string.trim().is_empty() {
        return cmd;
    }
    // Guess by installer family from the exe name.
    if lower.contains("unins0") {
        // Inno Setup
        format!("{cmd} /VERYSILENT /SUPPRESSMSGBOXES /NORESTART")
    } else if lower.contains("uninstall") || lower.contains("uninst") {
        // NSIS convention
        format!("{cmd} /S")
    } else {
        cmd
    }
}

/// Runs the vendor uninstaller. Abstracted so tests never execute
/// anything real and the UI can run it on a background thread.
pub trait CommandRunner: Send {
    /// Returns the process exit code.
    fn run(&self, command: &str) -> Result<i32, String>;
}

pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, command: &str) -> Result<i32, String> {
        let mut child = shell_command(command)
            .spawn()
            .map_err(|e| format!("err_uninstall_spawn: {e}"))?;
        // Poll with a generous cap: a hung uninstaller must not wedge
        // the tool forever. 10 minutes, then kill and report.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status.code().unwrap_or(-1)),
                Ok(None) => {
                    if std::time::Instant::now() > deadline {
                        let _ = child.kill();
                        return Err("err_uninstall_timeout".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                Err(e) => return Err(format!("err_uninstall_spawn: {e}")),
            }
        }
    }
}

fn shell_command(command: &str) -> std::process::Command {
    #[cfg(windows)]
    {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", command]);
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", command]);
        c
    }
}

/// Step-by-step outcome, reported verbatim to the user. Nothing is
/// hidden: a failed uninstaller still shows, and cleanup that ran
/// despite it is listed as such.
#[derive(Clone, Debug, Default)]
pub struct UninstallReport {
    pub command: String,
    pub exit_code: Option<i32>,
    pub command_error: Option<String>,
    pub backups: Vec<String>,
    pub removed: Vec<String>,
    pub remove_failed: Vec<String>,
    pub restored: Vec<String>,
    pub restore_note_no_record: bool,
}
