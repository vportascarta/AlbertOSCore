//! Compile l'interface Slint.

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".to_owned());
    slint_build::compile_with_config("slint/main.slint", config)
        .expect("les fichiers .slint doivent se compiler");
}
