//! `flint convert` for the browser: `convert` takes and gives bytes, picking the formats by the file names' extensions
//!
//! build with `cargo build -p flint-convert-wasm --profile wasm --target wasm32-unknown-unknown`, then
//! `wasm-bindgen --target web`. panics abort, leaving the instance unusable, so run it in a worker to restart

use wasm_bindgen::prelude::*;

#[wasm_bindgen(getter_with_clone)]
pub struct Converted {
    pub bytes: Vec<u8>,
    pub warnings: Vec<String>,
}

/// converts `data`, the contents of the file `input_name`, to the format of `output_name`. throws why it can't
#[wasm_bindgen]
pub fn convert(input_name: &str, output_name: &str, data: &[u8], scale: Option<f64>) -> Result<Converted, JsError> {
    // node boxes stay unformatted, as StyLua would triple the bundle
    flint_convert::convert(input_name, output_name, data, scale, Ok)
        .map(|c| Converted { bytes: c.bytes, warnings: c.warnings })
        .map_err(|e| JsError::new(&e))
}

/// whether `from` converts to `to`, by extension without the dot
#[wasm_bindgen]
pub fn supported(from: &str, to: &str) -> bool {
    flint_convert::supported(&from.to_ascii_lowercase(), &to.to_ascii_lowercase())
}

/// what converts to what, in words
#[wasm_bindgen]
pub fn describe_supported() -> String {
    flint_convert::SUPPORTED.to_string()
}
