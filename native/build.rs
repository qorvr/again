// Embeds Windows application metadata and the Again icon into Windows builds
// so Explorer, Task Manager, and SignPath see proper PE version info.
// On Linux and macOS this build script is a no-op.

fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/again.ico");
        res.set("ProductName", "Again");
        res.set("CompanyName", "pending");
        res.set("FileDescription", "Again - Reopen recently closed desktop apps");
        res.set("OriginalFilename", "again.exe");
        res.set("InternalName", "again");
        res.set("LegalCopyright", "pending");
        if let Err(err) = res.compile() {
            println!("cargo:warning=failed to embed Windows resources: {err}");
        }
    }
}
