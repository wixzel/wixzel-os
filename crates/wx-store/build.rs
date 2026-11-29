// Compile the Store window for the software renderer: its own images and
// glyphs are rasterised now (apps' icons and screenshots load at run time).
fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer);
    slint_build::compile_with_config("../../ui/store/app.slint", config)
        .expect("compile ui/store/app.slint");
}
