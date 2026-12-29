fn main() {
    #[cfg(target_os = "macos")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/pages.m");
        cc::Build::new()
            .file("src/pages.m")
            .flag("-fobjc-arc")
            .compile("mimir_pages");
        for framework in ["Foundation", "PDFKit", "AppKit", "Vision", "CoreGraphics"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
