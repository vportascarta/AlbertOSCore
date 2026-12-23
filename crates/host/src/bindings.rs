#![allow(
    missing_docs,
    missing_debug_implementations,
    clippy::all,
    clippy::pedantic,
    clippy::semicolon_outside_block,
    reason = "code généré par wasmtime"
)]

wasmtime::component::bindgen!({
    path: "../../wit",
    world: "module",
    imports: { default: async },
    exports: { default: async },
});
