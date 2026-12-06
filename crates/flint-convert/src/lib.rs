//! `flint convert`: converts a file to another format, picked by the extensions of their names. bytes in and bytes out,
//! so it works the same in the CLI and in the browser (wasm)

use std::path::Path;

mod b3d;
pub mod build;
mod deflate;
pub mod gltf;
mod nodebox;
pub mod parsers;
pub mod plural_forms;
pub mod po;
pub mod schematic;
mod x;

pub const SUPPORTED: &str = "`.b3d` and `.x` to `.gltf` or `.glb`, `.obj` to a node box `.lua`, `.tr` to `.po`, and schematics between `.mts`, `.we`, aaschems `.lua` and blockexchange `.zip`";

pub struct Converted {
    pub bytes: Vec<u8>,
    pub warnings: Vec<String>,
}

/// the extension of a file name, lowercase and without the dot
pub fn extension(name: &str) -> String {
    Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

/// whether `from` converts to `to`, extensions as [`extension`] gives them
pub fn supported(from: &str, to: &str) -> bool {
    let is_schematic = |e: &str| schematic::EXTENSIONS.contains(&e);
    matches!((from, to), ("b3d" | "x", "gltf" | "glb") | ("obj", "lua") | ("tr", "po")) || (is_schematic(from) && is_schematic(to))
}

/// converts `data`, the contents of the file `input_name`, to the format of `output_name`. only the names' last part
/// matters: its extension, `<textdomain>.<lang>` for `.tr` and the stem of `output_name` for schematics.
/// `scale` multiplies `.obj` node boxes, which `format_lua` formats
pub fn convert(
    input_name: &str,
    output_name: &str,
    data: &[u8],
    scale: Option<f64>,
    format_lua: impl FnOnce(String) -> Result<String, String>,
) -> Result<Converted, String> {
    let (from, to) = (extension(input_name), extension(output_name));
    if !supported(&from, &to) {
        return Err(format!("cannot convert `.{from}` to `.{to}`, only {SUPPORTED}"));
    }
    if scale.is_some() && from != "obj" {
        return Err("scale only applies to `.obj` files".to_string());
    }
    let text = || std::str::from_utf8(data).map_err(|_| "not UTF-8".to_string());
    let (bytes, warnings) = match (from.as_str(), to.as_str()) {
        ("b3d" | "x", "gltf" | "glb") => {
            let (gltf, warnings) = to_gltf(&from, data)?;
            let bytes = if to == "glb" { gltf.to_glb() } else { gltf.to_gltf() };
            (bytes, warnings.into_iter().map(|w| w.message).collect())
        }
        ("obj", "lua") => {
            let lua = format_lua(nodebox::convert(text()?, scale.unwrap_or(1.0))?)?;
            (lua.into_bytes(), Vec::new())
        }
        ("tr", "po") => (po::tr_to_po(Path::new(input_name), text()?)?.into_bytes(), Vec::new()),
        _ => {
            let name = Path::new(output_name).file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
            schematic::convert(&from, &to, data, &name)?
        }
    };
    Ok(Converted { bytes, warnings })
}

/// a `.b3d` or `.x` model, by `extension`, as glTF
pub fn to_gltf(extension: &str, data: &[u8]) -> Result<(gltf::Gltf, Vec<build::Warning>), String> {
    let (model, mut warnings) = read(extension, data)?;
    let (gltf, more) = model.finish()?;
    warnings.extend(more);
    Ok((gltf, warnings))
}

/// reads a `.b3d` or `.x` model, by `extension`, to finish as glTF
pub fn read(extension: &str, data: &[u8]) -> Result<(build::Builder, Vec<build::Warning>), String> {
    match extension {
        "x" => x::read(data),
        _ => Ok((b3d::read(data)?, Vec::new())),
    }
}
