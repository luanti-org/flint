//! parsers for the formats converted from that aren't converters themselves

pub mod b3d;
pub mod tr;

/// text without a byte order mark, with `\n` line endings
pub fn normalize(text: &str) -> String {
    text.trim_start_matches('\u{feff}').replace("\r\n", "\n")
}
