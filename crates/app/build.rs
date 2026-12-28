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
    });
}
