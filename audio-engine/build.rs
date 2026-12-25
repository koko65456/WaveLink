fn main() {
    println!("cargo:rerun-if-env-changed=OPUS_STATIC_LIB_DIR");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");

    // Static linking path used by multi-OS CI releases (Windows MSVC, macOS arm64/x64, portable Linux)
    // so end-users never have to manually install libopus.
    if let Ok(static_dir) = std::env::var("OPUS_STATIC_LIB_DIR") {
        if !static_dir.trim().is_empty() {
            println!("cargo:rustc-link-search=native={}", static_dir.trim());
            println!("cargo:rustc-link-lib=static=opus");
            return;
        }
    }

    pkg_config::Config::new()
        .atleast_version("1.3")
        .probe("opus")
        .expect(
            "libopus (opus-devel / libopus-dev / brew install opus, or OPUS_STATIC_LIB_DIR) is required to build wavelink-audio",
        );
}
