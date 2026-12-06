fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=macos/open_events.m");
        cc::Build::new()
            .file("macos/open_events.m")
            .flag("-fobjc-arc")
            .compile("open_events");
        println!("cargo:rustc-link-lib=framework=AppKit");
    }
}
