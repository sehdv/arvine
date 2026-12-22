fn main() {
    println!("cargo:rerun-if-changed=assets/arvine.ico");
    println!("cargo:rerun-if-changed=assets/arvine.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::path::Path::new("assets/arvine.ico").exists()
    {
        // Embed the app icon (taskbar, Alt+Tab, Explorer) when provided in assets/arvine.ico.
        if let Err(e) =
            embed_resource::compile("assets/arvine.rc", embed_resource::NONE).manifest_optional()
        {
            println!("cargo:warning=arvine.ico was not embedded: {e}");
        }
    }
}
