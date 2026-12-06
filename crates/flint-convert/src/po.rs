//! `.tr` to gettext `.po`, for `flint convert` and the fix of `luanti_legacy_tr_translation`

use std::collections::HashSet;
use std::io::BufWriter;
use std::path::Path;

use polib::catalog::Catalog;
use polib::message::Message;
use polib::metadata::CatalogMetadata;
use polib::po_file;

use crate::plural_forms;
use crate::parsers::tr;

pub fn tr_to_po(tr_path: &Path, text: &str) -> Result<String, String> {
    let (domain, lang) = domain_and_lang(tr_path)?;
    tr::parse(text).and_then(|tr| build_catalog(&tr, domain, lang)).and_then(|catalog| render(&catalog))
}

pub fn domain_and_lang(tr_path: &Path) -> Result<(&str, &str), String> {
    let name = tr_path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let stem = name.strip_suffix(".tr").unwrap_or(name);
    match (stem.split('.').next(), stem.rsplit_once('.')) {
        (Some(domain), Some((_, lang))) => Ok((domain, lang)),
        _ => Err("name must be <textdomain>.<lang>.tr".to_string()),
    }
}

pub fn build_catalog(tr: &tr::TrFile, file_domain: &str, lang: &str) -> Result<Catalog, String> {
    let header = format!(
        "MIME-Version: 1.0\n\
         Content-Type: text/plain; charset=UTF-8\n\
         Content-Transfer-Encoding: 8bit\n\
         Language: {lang}\n\
         Plural-Forms: {}\n",
        plural_forms::for_language(lang)
    );
    let metadata = CatalogMetadata::parse(&header).map_err(|e| e.to_string())?;
    let mut catalog = Catalog::new(metadata);
    let mut seen = HashSet::new();

    for entry in &tr.entries {
        let domain = match entry.textdomain.as_deref() {
            Some(d) if !d.is_empty() => d,
            _ => return Err(format!("line {}: entry has no `# textdomain:` above it", entry.line)),
        };
        if !seen.insert((domain, entry.source.as_str())) {
            continue;
        }
        let mut message = Message::build_singular();
        message.with_msgid(entry.source.clone()).with_msgstr(entry.translation.clone());
        if domain != file_domain {
            message.with_msgctxt(domain.to_string());
        }
        if !entry.comments.is_empty() {
            message.with_translator_comments(entry.comments.join("\n"));
        }
        catalog.append_or_update(message.done());
    }
    Ok(catalog)
}

pub fn render(catalog: &Catalog) -> Result<String, String> {
    let mut writer = BufWriter::new(Vec::new());
    po_file::write(catalog, &mut writer).map_err(|e| e.to_string())?;
    let bytes = writer.into_inner().map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}
