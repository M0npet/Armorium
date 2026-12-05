//! Starting a program as Administrator (Windows asks the user first).

/// Starts `exe` with `args` as Administrator through the "runas" verb
/// (the UAC prompt). Returns once it started, or `false` when the user
/// said no or it failed. Blocks while the prompt is shown.
#[allow(unsafe_code)]
pub fn run_as_admin(exe: &std::path::Path, args: &str) -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (verb, file, params) = (w("runas"), w(&exe.display().to_string()), w(args));
    // SAFETY: valid zero-terminated strings; no owner window.
    let h = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success.
    h as usize > 32
}
