//! Start with Windows: a Task Scheduler task that starts Armorium hidden
//! in the tray (`--tray`) when you sign in, with the highest rights you
//! have. As Administrator the headset opens without a UAC prompt each time.
//!
//! A task rather than the Run key: programs from the Run key can't start
//! elevated. The task also runs on battery and has no time limit (the
//! defaults of `schtasks /Create` would stop it after three days or when
//! the laptop is unplugged). Elsewhere there is no autostart yet.

/// Name of the task in Task Scheduler.
#[cfg_attr(not(windows), allow(dead_code))]
const TASK: &str = "Armorium";

/// Argument the task starts Armorium with: hidden, in the tray.
pub const TRAY_ARG: &str = "--tray";

/// The task definition for `exe`, run for `user` (`DOMAIN\name`).
#[cfg_attr(not(windows), allow(dead_code))]
fn task_xml(exe: &str, dir: &str, user: &str) -> String {
    let (exe, dir, user) = (esc(exe), esc(dir), esc(user));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Armorium: starts in the notification area when you sign in.</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>{TRAY_ARG}</Arguments>
      <WorkingDirectory>{dir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// Escapes text for XML.
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(windows)]
mod sys {
    use super::{task_xml, TASK};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Output};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn schtasks(args: &[&str]) -> std::io::Result<Output> {
        Command::new("schtasks.exe")
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
    }

    /// What went wrong, from schtasks' own message.
    fn why(o: &Output) -> String {
        let msg = String::from_utf8_lossy(&o.stderr).trim().to_string();
        if msg.is_empty() {
            format!("schtasks exit code {}", o.status.code().unwrap_or(-1))
        } else {
            msg
        }
    }

    /// Whether the task exists.
    pub fn enabled() -> bool {
        schtasks(&["/Query", "/TN", TASK]).is_ok_and(|o| o.status.success())
    }

    /// Creates (or replaces) the task for this exe, or deletes it.
    pub fn set(on: bool) -> Result<(), String> {
        if !on {
            let o = schtasks(&["/Delete", "/TN", TASK, "/F"]).map_err(|e| e.to_string())?;
            return if o.status.success() || !enabled() {
                Ok(())
            } else {
                Err(why(&o))
            };
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dir = exe
            .parent()
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
            (Ok(d), Ok(u)) => format!("{d}\\{u}"),
            (_, Ok(u)) => u,
            _ => return Err("USERNAME is not set".into()),
        };
        let xml = task_xml(&exe.display().to_string(), &dir, &user);
        // schtasks reads the file as UTF-16 (as declared), with a BOM.
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
        let path = std::env::temp_dir().join("armorium-task.xml");
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        let file = path.display().to_string();
        let result = schtasks(&["/Create", "/TN", TASK, "/XML", &file, "/F"]);
        let _ = std::fs::remove_file(&path);
        let o = result.map_err(|e| e.to_string())?;
        if o.status.success() {
            Ok(())
        } else {
            Err(why(&o))
        }
    }
}

#[cfg(windows)]
pub use sys::{enabled, set};

/// No autostart on this OS yet.
#[cfg(not(windows))]
pub fn enabled() -> bool {
    false
}

/// No autostart on this OS yet.
#[cfg(not(windows))]
pub fn set(_on: bool) -> Result<(), String> {
    Err("only on Windows so far".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_starts_hidden_elevated_and_without_limits() {
        let x = task_xml(r"C:\A&B\armorium-gui.exe", r"C:\A&B", r"PC\MK");
        assert!(x.contains(r"<Command>C:\A&amp;B\armorium-gui.exe</Command>"));
        assert!(x.contains("<Arguments>--tray</Arguments>"));
        assert!(x.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(x.contains(r"<UserId>PC\MK</UserId>"));
        assert!(x.contains("<DisallowStartIfOnBatteries>false"));
        assert!(x.contains("<ExecutionTimeLimit>PT0S"));
        assert!(!x.contains("A&B"));
    }
}
