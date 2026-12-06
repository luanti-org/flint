//! `flint convert`: convert a file to another format, picked by their extensions

use std::fs;
use std::path::Path;

use flint_convert::{SUPPORTED, extension, supported};

use crate::config::Config;

pub fn run(config: &Config, input: &Path, output: &Path, scale: Option<f64>) -> Result<(), String> {
    let name = |path: &Path| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (input_name, output_name) = (name(input), name(output));
    let (from, to) = (extension(&input_name), extension(&output_name));
    if !supported(&from, &to) {
        return Err(format!("cannot convert `.{from}` to `.{to}`, only {SUPPORTED}"));
    }
    if scale.is_some() && from != "obj" {
        return Err("`--scale` only applies to `.obj` files".to_string());
    }
    let data = fs::read(input).map_err(|e| format!("cannot read {}: {e}", input.display()))?;

    // like `flint format` would, e.g. for long numbers
    let format_lua = |lua: String| crate::format::format_code(&lua, config.stylua()?);
    let converted = flint_convert::convert(&input_name, &output_name, &data, scale, format_lua)
        .map_err(|e| format!("{}: {e}", input.display()))?;

    for warning in converted.warnings {
        eprintln!("warning: {}: {warning}", input.display());
    }
    fs::write(output, converted.bytes).map_err(|e| format!("cannot write {}: {e}", output.display()))?;
    println!("converted {} to {}", input.display(), output.display());
    Ok(())
}
