//! Informations de version intégrées à emogif.exe (Propriétés › Détails) :
//! un exécutable sans éditeur ni description paraît suspect aux antivirus
//! et à SmartScreen. La version vient de Cargo.toml.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set("ProductName", "Emogif")
        .set("FileDescription", "Emogif — roue de GIFs aussi rapide que des emojis")
        .set("CompanyName", "Emogif")
        .set("LegalCopyright", "© Emogif contributors")
        .set("OriginalFilename", "emogif.exe")
        .set("InternalName", "emogif");
    // Pas de droits administrateur : déclaré explicitement dans le manifeste.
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
        // Sans outils de ressources (rc.exe), on compile quand même.
        println!("cargo:warning=ressources Windows non intégrées : {e}");
    }
}
