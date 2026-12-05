use slint_build::{CompilerConfiguration, EmbedResourcesKind};

fn main() {
    // Görselleri ikiliye göm: Android'de dosya yolu yoktur.
    let cfg = CompilerConfiguration::new().embed_resources(EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/app.slint", cfg).unwrap();
}
