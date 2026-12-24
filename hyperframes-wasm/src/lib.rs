#![forbid(unsafe_code)]

use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn hyperrattle_wasm_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
