//! Compiles the Slint user interface and, for Windows, puts the icon and
//! version into the exe.

fn main() {
    windows_resources();
    // The dark Fluent style matches the app's own dark theme for the few
    // standard widgets it uses (AboutSlint).
    // Translations are compiled into the app (lang/<code>/LC_MESSAGES/
    // armorium-gui.po). Messages have no context: the English text is the key.
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint UI compiles");
}

/// Icon, name and version in the exe (Explorer, Task Manager, the
/// uninstall list). Needs the Windows SDK's `rc.exe`, which the MSVC build
/// tools bring along.
fn windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=assets/armorium.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/armorium.ico")
        .set("FileDescription", "Armorium")
        .set("ProductName", "Armorium")
        .set("CompanyName", "M0npet")
        .set("LegalCopyright", "Armorium contributors, MIT licence")
        .set("OriginalFilename", "armorium-gui.exe");
    res.compile()
        .expect("Windows resources compile (rc.exe from the Windows SDK)");
}
