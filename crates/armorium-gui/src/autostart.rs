//! Start with Windows: a Task Scheduler task that starts Armorium hidden
//! in the tray (`--tray`) when you sign in, with the highest rights you
//! have. As Administrator the headset opens without a UAC prompt each time.
//!
//! A task rather than the Run key: programs from the Run key can't start
//! elevated. The task also runs on battery and has no time limit (the
//! defaults of `schtasks /Create` would stop it after three days or when
//! the laptop is unplugged).
//!
//! Linux: an XDG autostart entry (`~/.config/autostart/armorium.desktop`),
//! which KDE Plasma, GNOME, Xfce, Cinnamon, MATE, LXQt and systemd's
//! xdg-autostart generator all read. An AppImage is started from its
//! file, not from where it is mounted. Elsewhere there is no autostart yet.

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

/// The autostart entry for `exe` (Linux).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn desktop_entry(exe: &str) -> String {
    // Exec quoting (Desktop Entry spec): inside quotes escape " ` $ \ with
    // a backslash; then the value itself escapes backslashes; % is %%.
    let quoted = exe
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$")
        .replace('\\', "\\\\")
        .replace('%', "%%");
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Armorium\n\
         Comment=Starts Armorium in the tray when you sign in\n\
         Exec=\"{quoted}\" {TRAY_ARG}\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n\
         X-GNOME-Autostart-Delay=2\n\
         X-KDE-autostart-after=panel\n"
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

    /// schtasks output: UTF-16 (with a BOM) or the console's code page.
    fn text(bytes: &[u8]) -> String {
        if bytes.starts_with(&[0xFF, 0xFE]) {
            let units: Vec<u16> = bytes[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            String::from_utf16_lossy(&units)
        } else {
            String::from_utf8_lossy(bytes).into_owned()
        }
    }

    /// Whether the task exists. If it starts another copy of Armorium
    /// (an older one, before installing), it is pointed at this one.
    pub fn enabled() -> bool {
        let Ok(o) = schtasks(&["/Query", "/TN", TASK, "/XML"]) else {
            return false;
        };
        if !o.status.success() {
            return false;
        }
        // The path is compared case-insensitively, as Windows does.
        let xml = text(&o.stdout).to_lowercase();
        if let Ok(exe) = std::env::current_exe() {
            let exe = super::esc(&exe.display().to_string()).to_lowercase();
            if exe.is_ascii() && !xml.contains(&exe) {
                let _ = set(true);
            }
        }
        true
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

#[cfg(target_os = "linux")]
mod sys {
    use super::desktop_entry;
    use std::path::PathBuf;

    fn path() -> Option<PathBuf> {
        let config = match std::env::var_os("XDG_CONFIG_HOME") {
            Some(c) if !c.is_empty() => PathBuf::from(c),
            _ => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
        };
        Some(config.join("autostart").join("armorium.desktop"))
    }

    /// Whether the entry exists and isn't switched off.
    pub fn enabled() -> bool {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .is_some_and(|t| {
                !t.lines().any(|l| {
                    let l = l.replace(' ', "");
                    l == "Hidden=true" || l == "X-GNOME-Autostart-enabled=false"
                })
            })
    }

    /// Writes the entry for this program, or removes it.
    pub fn set(on: bool) -> Result<(), String> {
        let path = path().ok_or("HOME is not set")?;
        if !on {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            };
        }
        // An AppImage runs from a new mount each time: start the file.
        let exe = match std::env::var_os("APPIMAGE") {
            Some(a) => PathBuf::from(a),
            None => std::env::current_exe().map_err(|e| e.to_string())?,
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, desktop_entry(&exe.display().to_string())).map_err(|e| e.to_string())
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub use sys::{enabled, set};

/// Whether this OS can start Armorium at sign-in.
pub const AVAILABLE: bool = cfg!(any(windows, target_os = "linux"));

/// No autostart on this OS yet.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn enabled() -> bool {
    false
}

/// No autostart on this OS yet.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn set(_on: bool) -> Result<(), String> {
    Err("not on this system yet".into())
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

    #[test]
    fn desktop_entry_quotes_the_path() {
        let e = desktop_entry("/home/user/My Apps/armorium-gui");
        assert!(e.contains("Exec=\"/home/user/My Apps/armorium-gui\" --tray\n"));
        assert!(e.starts_with("[Desktop Entry]\nType=Application\n"));
        let e = desktop_entry("/opt/a$b\"c%");
        assert!(e.contains(r#"Exec="/opt/a\\$b\\"c%%" --tray"#), "{e}");
    }
}
