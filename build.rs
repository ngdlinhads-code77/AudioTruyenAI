fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = tauri_winres::WindowsResource::new();
        res.set_icon("assets/app.ico");
        res.set("ProductName", "Audio Truyện AI");
        res.set("FileDescription", "Audio Truyện AI Desktop");
        if let Err(e) = res.compile() {
            println!("cargo:warning=winres compile failed: {e}");
        }
    }
}
