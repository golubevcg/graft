use std::path::Path;

fn main() {
    // The magnifier cursor over the photo uses `MouseCursor.custom`, still experimental in
    // Slint 1.19.
    // SAFETY: build scripts are single-threaded at this point.
    unsafe { std::env::set_var("SLINT_ENABLE_EXPERIMENTAL_FEATURES", "custom-mouse-cursor") };
    slint_build::compile("ui/app.slint").expect("Slint build failed");
    icon();
}

/// Embeds the app icon (`assets/icon/graft.ico`, with its hand-tuned 16, 20 and 24 px images)
/// in the Windows executable: Explorer shows it, and the window and taskbar icons are loaded
/// from it (`main.rs`, `windows_icons`). macOS uses `assets/icon/graft.icns` in an app bundle.
fn icon() {
    let ico = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon/graft.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let ico = ico.canonicalize().expect("assets/icon/graft.ico");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let rc = out.join("graft.rc");
    let path = ico
        .display()
        .to_string()
        .replace(r"\\?\", "")
        .replace('\\', "\\\\");
    std::fs::write(&rc, format!("1 ICON \"{path}\"\n")).expect("graft.rc");
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_optional()
        .expect("embedding the icon");
}
