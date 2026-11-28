// Compile the Files window for the software renderer: images and the glyphs
// of every font it uses are rasterised now, so nothing is decoded at run time.
fn main() {
    // Font sizes to bake come from .cargo/config.toml (the type tokens).
    println!("cargo:rerun-if-env-changed=SLINT_FONT_SIZES");
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer);
    slint_build::compile_with_config("../../ui/files/files.slint", config)
        .expect("compile ui/files/files.slint");
}
