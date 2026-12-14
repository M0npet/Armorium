//! For Windows: the icon, name and version in the exe (Explorer, Task
//! Manager, the uninstall list).

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Needs the Windows SDK's `rc.exe`, which the MSVC build tools bring
    // along.
    println!("cargo:rerun-if-changed=assets/armorium.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/armorium.ico")
        .set("FileDescription", "Armorium")
        .set("ProductName", "Armorium")
        .set("CompanyName", "M0npet")
        .set("LegalCopyright", "Armorium contributors, MIT licence")
        .set("OriginalFilename", "armorium-app.exe");
    res.compile()
        .expect("Windows resources compile (rc.exe from the Windows SDK)");
}
