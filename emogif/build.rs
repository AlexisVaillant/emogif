//! Version information embedded in emogif.exe (Properties › Details): an
//! executable without a publisher or description looks suspicious to
//! antivirus software and SmartScreen. The version comes from Cargo.toml.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set("ProductName", "Emogif")
        .set("FileDescription", "Emogif — a GIF wheel as fast as emojis")
        .set("CompanyName", "Emogif")
        .set("LegalCopyright", "© Emogif contributors")
        .set("OriginalFilename", "emogif.exe")
        .set("InternalName", "emogif");
    // No administrator rights: declared explicitly in the manifest.
    res.set_manifest(
        r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>"#,
    );
    if let Err(e) = res.compile() {
        // Without the resource tools (rc.exe), build anyway.
        println!("cargo:warning=Windows resources not embedded: {e}");
    }
}
