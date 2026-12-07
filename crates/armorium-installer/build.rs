//! Icon, version and the manifest that asks Windows for Administrator
//! rights (installing into Program Files and the audio engine needs them).

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=../armorium-gui/assets/armorium.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../armorium-gui/assets/armorium.ico")
        .set("FileDescription", "Armorium Setup")
        .set("ProductName", "Armorium")
        .set("CompanyName", "M0npet")
        .set("LegalCopyright", "Armorium contributors, MIT licence")
        .set_manifest(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>"#,
        );
    // Only the installer: armorium-pack runs in builds, without elevation.
    res.compile_for("armorium-installer")
        .expect("Windows resources compile (rc.exe from the Windows SDK)");
}
