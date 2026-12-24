//! Compile l'interface Slint, avec les composants de slint-kit et de `SlintPlot`.

use std::collections::HashMap;

use slint_build::DefaultTranslationContext;

fn main() {
    // Un dossier de plus est une langue de plus : Slint ne surveille que ceux qu'il a lus.
    println!("cargo::rerun-if-changed=../../lang");
    let libraries = HashMap::from([("slintplot".to_owned(), slintplot::library_path())]);
    let config = slint_kit_build::config_with_libraries(libraries)
        .with_default_translation_context(DefaultTranslationContext::None)
        .with_bundled_translations("../../lang");
    slint_kit_build::compile_with_config("slint/main.slint", config)
        .expect("les fichiers .slint doivent se compiler");
}
