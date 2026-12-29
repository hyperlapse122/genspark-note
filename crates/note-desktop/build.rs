fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/wifi/core_wlan.m");
        println!("cargo:rerun-if-changed=examples/Info.plist");
        let manifest =
            std::env::var("CARGO_MANIFEST_DIR").expect("Cargo provides the manifest path");
        println!("cargo:rustc-link-arg-examples=-Wl,-sectcreate,__TEXT,__info_plist,{manifest}/examples/Info.plist");
        println!("cargo:rustc-link-lib=framework=CoreLocation");
        println!("cargo:rustc-link-lib=framework=CoreWLAN");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=Security");
        println!("cargo:rustc-link-lib=framework=SecurityFoundation");
        cc::Build::new()
            .file("src/wifi/core_wlan.m")
            .compiler("/usr/bin/clang")
            .flag("-fobjc-arc")
            .compile("note_core_wlan");
    }
}
