// Compile the Settings window for the software renderer: images and glyphs
// are rasterised now, so nothing is decoded or loaded at run time.
fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer);
    slint_build::compile_with_config("../../ui/settings/app.slint", config)
        .expect("compile ui/settings/app.slint");
}
