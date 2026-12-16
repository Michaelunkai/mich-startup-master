fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() == "windows" {
        println!("cargo:rustc-link-lib=dylib=dwmapi");
        println!("cargo:rustc-link-lib=dylib=advapi32");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/MichStartupMaster.ico");
        res.set_manifest(include_str!("app.manifest"));
        res.set("FileDescription", "Mich Startup Master");
        res.set("ProductName", "Mich Startup Master");
        let ver = format!("{}.0", std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "3.1.2".into()));
        res.set("FileVersion", &ver);
        res.set("ProductVersion", &ver);
        res.compile().expect("embed windows resources");
    }
}
