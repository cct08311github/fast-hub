//! Embeds the icon, the version and the manifest.
#[path = "../../tools/resources.rs"]
mod resources;

fn main() {
    // The key is built into the program.
    println!("cargo:rerun-if-env-changed=FASTSETUP_TEST_KEY");
    resources::embed(&resources::Program {
        manifest: "FastSetup.manifest",
        icon: "fast-setup.ico",
        description: "FastSetup 安裝與更新",
        internal_name: "fast-setup",
        file_name: "FastSetup.exe",
        product_name: "FastSetup",
        version: "CARGO_PKG_VERSION",
    });
}
