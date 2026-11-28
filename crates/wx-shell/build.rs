// Compile the dock's Slint UI. Images and the glyphs of every font it uses
// are rasterised now, for the software renderer, so the shell decodes no SVG
// and loads no font at run time.
fn main() {
    // Font sizes to bake come from .cargo/config.toml (the type tokens).
    println!("cargo:rerun-if-env-changed=SLINT_FONT_SIZES");
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer);
    slint_build::compile_with_config("../../ui/shell/wx-shell.slint", config)
        .expect("compile ui/shell/shell.slint");
}
