// Compile the welcome screens for the software renderer: images and glyphs
// are rasterised now, so nothing is decoded or loaded at run time.
#![allow(unsafe_code)]

fn main() {
    // The workspace bakes the type tokens' sizes (.cargo/config.toml); the
    // welcome also uses heading-xl (30), display-md (36) and the hello word
    // (96, or 56 when compact), so it adds
    // those here rather than growing every other binary.
    let sizes = std::env::var("SLINT_FONT_SIZES").unwrap_or_default();
    let mut all: Vec<&str> = sizes.split(',').filter(|s| !s.is_empty()).collect();
    for extra in ["30", "36", "56", "96"] {
        if !all.contains(&extra) {
            all.push(extra);
        }
    }
    // SAFETY: the build script is single-threaded; the Slint compiler below
    // reads the variable in this process.
    unsafe { std::env::set_var("SLINT_FONT_SIZES", all.join(",")) };
    println!("cargo:rerun-if-env-changed=SLINT_FONT_SIZES");
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer);
    slint_build::compile_with_config("../../ui/welcome/welcome.slint", config)
        .expect("compile ui/welcome/welcome.slint");
}
