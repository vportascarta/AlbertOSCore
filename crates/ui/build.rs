//! Compile l'interface Slint, avec les composants de slint-kit et de `SlintPlot`.

use std::collections::HashMap;

fn main() {
    let libraries = HashMap::from([("slintplot".to_owned(), slintplot::library_path())]);
    let config = slint_kit_build::config_with_libraries(libraries);
    slint_kit_build::compile_with_config("slint/main.slint", config)
        .expect("les fichiers .slint doivent se compiler");
}
