//! The installer's few messages in English, Ukrainian and German (the
//! languages of the app), picked from the Windows display language.

// Only the Windows installer shows them (and the tests check them).
#![cfg_attr(not(windows), allow(dead_code))]

/// A message of the installer.
#[derive(Clone, Copy)]
pub enum Msg {
    /// `{v}` version, `{dir}` folder.
    AskInstall,
    /// `{old}` installed version, `{v}` new one.
    AskUpdate,
    AskClose,
    /// `{v}` version.
    Installed,
    /// `{e}` error.
    InstallFailed,
    NoPayload,
    AskUninstall,
    AskDeleteSettings,
    Uninstalled,
    /// `{e}` error.
    UninstallFailed,
    Title,
}

/// Which language the messages are in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    /// English.
    En,
    /// Ukrainian.
    Uk,
    /// German.
    De,
}

impl Lang {
    /// From a Windows LANGID (primary language in the low 10 bits).
    pub fn from_langid(id: u16) -> Self {
        match id & 0x3ff {
            0x22 => Self::Uk,
            0x07 => Self::De,
            _ => Self::En,
        }
    }
}

/// The text of `m` in `lang`, with `{name}` placeholders filled from `args`.
pub fn text(lang: Lang, m: Msg, args: &[(&str, &str)]) -> String {
    let mut s = raw(lang, m).to_string();
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

fn raw(lang: Lang, m: Msg) -> &'static str {
    use Lang::*;
    use Msg::*;
    match (lang, m) {
        (_, Title) => "Armorium",
        (En, AskInstall) => "Install Armorium {v}?\n\nFolder: {dir}\nA shortcut is added to the Start menu.",
        (Uk, AskInstall) => "Встановити Armorium {v}?\n\nПапка: {dir}\nЯрлик з'явиться в меню «Пуск».",
        (De, AskInstall) => "Armorium {v} installieren?\n\nOrdner: {dir}\nEine Verknüpfung kommt ins Startmenü.",
        (En, AskUpdate) => "Update Armorium {old} to {v}?\n\nYour settings and profiles stay.",
        (Uk, AskUpdate) => "Оновити Armorium {old} до {v}?\n\nВаші налаштування й профілі залишаться.",
        (De, AskUpdate) => "Armorium {old} auf {v} aktualisieren?\n\nDeine Einstellungen und Profile bleiben.",
        (En, AskClose) => "Armorium is running. Close it to continue?",
        (Uk, AskClose) => "Armorium запущено. Закрити його, щоб продовжити?",
        (De, AskClose) => "Armorium läuft. Zum Fortfahren schließen?",
        (En, Installed) => "Armorium {v} is installed.\n\nStart it now?",
        (Uk, Installed) => "Armorium {v} встановлено.\n\nЗапустити зараз?",
        (De, Installed) => "Armorium {v} ist installiert.\n\nJetzt starten?",
        (En, InstallFailed) => "Armorium could not be installed:\n\n{e}",
        (Uk, InstallFailed) => "Не вдалося встановити Armorium:\n\n{e}",
        (De, InstallFailed) => "Armorium konnte nicht installiert werden:\n\n{e}",
        (En, NoPayload) => "This installer contains no program (it was built without one).",
        (Uk, NoPayload) => "У цьому інсталяторі немає програми (його зібрали без неї).",
        (De, NoPayload) => "Dieser Installer enthält kein Programm (ohne gebaut).",
        (En, AskUninstall) => "Remove Armorium?\n\nThe sound engine is taken off your outputs and microphones, and their own effects come back.",
        (Uk, AskUninstall) => "Видалити Armorium?\n\nЗвуковий рушій буде знято з виходів і мікрофонів, їхні власні ефекти повернуться.",
        (De, AskUninstall) => "Armorium entfernen?\n\nDie Sound-Engine wird von Ausgängen und Mikrofonen entfernt, ihre eigenen Effekte kommen zurück.",
        (En, AskDeleteSettings) => "Also delete your settings (lighting, sound, profiles)?\n\nFirmware backups are kept.",
        (Uk, AskDeleteSettings) => "Видалити також ваші налаштування (підсвітка, звук, профілі)?\n\nРезервні копії прошивки залишаться.",
        (De, AskDeleteSettings) => "Auch deine Einstellungen löschen (Beleuchtung, Klang, Profile)?\n\nFirmware-Sicherungen bleiben.",
        (En, Uninstalled) => "Armorium has been removed.",
        (Uk, Uninstalled) => "Armorium видалено.",
        (De, Uninstalled) => "Armorium wurde entfernt.",
        (En, UninstallFailed) => "Armorium could not be removed completely:\n\n{e}",
        (Uk, UninstallFailed) => "Не вдалося повністю видалити Armorium:\n\n{e}",
        (De, UninstallFailed) => "Armorium konnte nicht vollständig entfernt werden:\n\n{e}",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_placeholders() {
        let t = text(
            Lang::Uk,
            Msg::AskUpdate,
            &[("old", "0.1.0"), ("v", "0.2.0")],
        );
        assert!(t.starts_with("Оновити Armorium 0.1.0 до 0.2.0?"));
    }

    #[test]
    fn language_from_langid() {
        assert_eq!(Lang::from_langid(0x0422), Lang::Uk);
        assert_eq!(Lang::from_langid(0x0407), Lang::De);
        assert_eq!(Lang::from_langid(0x0c07), Lang::De);
        assert_eq!(Lang::from_langid(0x0409), Lang::En);
        assert_eq!(Lang::from_langid(0x0419), Lang::En);
    }
}
