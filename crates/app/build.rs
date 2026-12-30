//! Embeds the icon, the version, and the manifest, which asks for the controls of this century.
#[path = "../../tools/resources.rs"]
mod resources;

fn main() {
    resources::embed(&resources::Program {
        manifest: "fast-hub.manifest",
        icon: "fast-hub.ico",
        description: "FastHub 啟動中心",
        internal_name: "fast-hub",
        file_name: "FastHub.exe",
        product_name: "FastHub",
        version: "FAST_VERSION",
    });

    // Give the pretended tools a real file version too. Without it the launcher always falls back to
    // opening the program without arguments, so the Windows test would miss a wrong version threshold.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        let resource = out.join(if msvc { "app.res" } else { "app.o" });
        println!("cargo:rustc-link-arg-examples={}", resource.display());
    }
}
