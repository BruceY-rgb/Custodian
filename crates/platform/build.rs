fn main() {
    println!("cargo:rerun-if-changed=src/mac_process.c");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/docker/peer.m");
        println!("cargo:rustc-link-lib=framework=Security");
        println!("cargo:rustc-link-lib=bsm");
        println!("cargo:rerun-if-changed=src/mac_files.m");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=AppKit");
        cc::Build::new()
            .file("src/mac_files.m")
            .file("src/docker/peer.m")
            .flag("-fobjc-arc")
            .compile("custodian_files");
        cc::Build::new()
            .file("src/mac_process.c")
            .compile("custodian_proc");
    }
}
