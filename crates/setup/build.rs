fn main() {
    println!("cargo:rerun-if-changed=FastSetup.manifest");
    println!("cargo:rerun-if-env-changed=FASTSETUP_TEST_KEY");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("FastSetup.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    }
}
