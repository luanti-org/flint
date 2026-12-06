//! `luanti_legacy_tr_translation`: `locale/*.tr`, fixed by converting them to gettext `locale/*.po`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use polib::catalog::Catalog;
use polib::po_file;

use super::{Fix, Problem, list_dir, read_optional};
use flint_convert::po::{build_catalog, domain_and_lang, render};
use crate::content_type::ContentType;
use crate::parsers::tr;

pub const NAME: &str = "luanti_legacy_tr_translation";

const LOCALE_DIR: &str = "locale";

pub(super) fn check(dir: &Path, _: ContentType) -> Result<Vec<Problem>, String> {
    let mut problems = Vec::new();
    for tr_path in tr_files(&dir.join(LOCALE_DIR))? {
        let (message, fix) = match convert(&tr_path)? {
            Ok(fix) => ("`.tr` translations are deprecated, use gettext `.po`".to_string(), Some(fix)),
            Err(e) => (format!("`.tr` translations are deprecated, and this can't be converted to `.po`: {e}"), None),
        };
        problems.push(Problem { path: tr_path, message, fix });
    }
    Ok(problems)
}

fn convert(tr_path: &Path) -> Result<Result<Fix, String>, String> {
    let (domain, lang) = match domain_and_lang(tr_path) {
        Ok(found) => found,
        Err(e) => return Ok(Err(e)),
    };
    let po_path = tr_path.with_extension("po");

    let text = read_optional(tr_path)?.unwrap_or_default();
    let catalog = match tr::parse(&text).and_then(|tr| build_catalog(&tr, domain, lang)) {
        Ok(catalog) => catalog,
        Err(e) => return Ok(Err(e)),
    };

    let mut fix = Fix::default();
    match read_optional(&po_path)? {
        None => fix.write(&po_path, render(&catalog)?),
        Some(existing) => {
            let existing = match parse_po(&existing) {
                Ok(existing) => existing,
                Err(e) => return Ok(Err(format!("cannot compare with {}: {e}", po_path.display()))),
            };
            if translations(&catalog, domain) != translations(&existing, domain) {
                return Ok(Err(format!("does not match {}", po_path.display())));
            }
        }
    }
    fix.migrate(tr_path, po_path);
    Ok(Ok(fix))
}

fn tr_files(locale_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = list_dir(locale_dir)?;
    files.retain(|path| path.is_file() && path.extension().is_some_and(|ext| ext == tr::EXTENSION));
    Ok(files)
}

fn parse_po(text: &str) -> Result<Catalog, String> {
    crate::panic_guard::catch(|| po_file::parse_from_reader(text.as_bytes()))
        .map_err(|_| "malformed .po file".to_string())?
        .map_err(|e| e.to_string())
}

fn translations(catalog: &Catalog, file_domain: &str) -> BTreeMap<(String, String), String> {
    catalog
        .messages()
        .filter(|m| m.is_translated() && !m.is_fuzzy())
        .map(|m| {
            let domain = m.msgctxt().unwrap_or(file_domain).to_string();
            match (m.msgstr(), m.msgid_plural()) {
                (Ok(msgstr), _) => ((domain, m.msgid().to_string()), msgstr.to_string()),
                (_, Ok(plural)) => ((domain, m.msgid().to_string()), format!("<plural: {plural}>")),
                _ => unreachable!("a message is either singular or plural"),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert(tr_text: &str) -> String {
        let tr = tr::parse(tr_text).unwrap();
        render(&build_catalog(&tr, "mymod", "de").unwrap()).unwrap()
    }

    #[test]
    fn header() {
        let po = convert("# textdomain: mymod\na=b\n");
        assert!(po.starts_with("msgid \"\"\nmsgstr \"\"\n"), "{po}");
        assert!(po.contains("\"Content-Type: text/plain; charset=UTF-8\\n\""), "{po}");
        assert!(po.contains("\"Language: de\\n\""), "{po}");
        assert!(po.contains("\"Plural-Forms: nplurals=2; plural=(n != 1);\\n\""), "{po}");
    }

    #[test]
    fn entry_in_file_domain_has_no_msgctxt() {
        let po = convert("# textdomain: mymod\nHello @1=Hallo @1\n");
        assert!(po.contains("msgid \"Hello @1\"\nmsgstr \"Hallo @1\"\n"), "{po}");
        assert!(!po.contains("msgctxt"), "{po}");
    }

    #[test]
    fn other_domain_gets_msgctxt() {
        let po = convert("# textdomain: other\na=b\n");
        assert!(po.contains("msgctxt \"other\"\nmsgid \"a\"\nmsgstr \"b\"\n"), "{po}");
    }

    #[test]
    fn escapes_become_po_escapes() {
        let po = convert("# textdomain: mymod\na@=b \"q\"=x@ny\n");
        assert!(po.contains("msgid \"a=b \\\"q\\\"\"\n"), "{po}");
        assert!(po.contains("msgstr \"x\\ny\"\n"), "{po}");
    }

    #[test]
    fn untranslated_and_comments() {
        let po = convert("# textdomain: mymod\n# note\na=\n");
        assert!(po.contains("# note\nmsgid \"a\"\nmsgstr \"\"\n"), "{po}");
    }

    #[test]
    fn first_duplicate_wins() {
        let po = convert("# textdomain: mymod\na=first\na=second\n");
        assert!(po.contains("msgstr \"first\""), "{po}");
        assert!(!po.contains("second"), "{po}");
    }

    #[test]
    fn missing_textdomain_is_error() {
        let tr = tr::parse("a=b\n").unwrap();
        assert!(build_catalog(&tr, "mymod", "de").is_err());
        let tr = tr::parse("# textdomain:\na=b\n").unwrap();
        assert!(build_catalog(&tr, "mymod", "de").is_err());
    }

    #[test]
    fn output_round_trips_through_polib() {
        let tr = tr::parse("# textdomain: mymod\na@nb=c\n# textdomain: other\nd=e\nf=\n").unwrap();
        let catalog = build_catalog(&tr, "mymod", "de").unwrap();
        let parsed = po_file::parse_from_reader(render(&catalog).unwrap().as_bytes()).unwrap();
        assert_eq!(translations(&parsed, "mymod"), translations(&catalog, "mymod"));
        assert_eq!(translations(&catalog, "mymod").len(), 2);
    }

    #[test]
    fn malformed_po_is_error_not_panic() {
        let err = parse_po("msgid \"\"\nmsgstr \"unterminated\n\"\n").err().unwrap();
        assert_eq!(err, "malformed .po file");
    }

    #[test]
    fn fuzzy_and_msgctxt_defaults_are_compared_like_luanti() {
        let po = "msgid \"\"\nmsgstr \"Content-Type: text/plain; charset=UTF-8\\n\"\n\n\
                  msgctxt \"mymod\"\nmsgid \"a\"\nmsgstr \"b\"\n\n\
                  #, fuzzy\nmsgid \"c\"\nmsgstr \"d\"\n";
        let parsed = po_file::parse_from_reader(po.as_bytes()).unwrap();
        let tr = tr::parse("# textdomain: mymod\na=b\nc=\n").unwrap();
        let ours = build_catalog(&tr, "mymod", "de").unwrap();
        assert_eq!(translations(&parsed, "mymod"), translations(&ours, "mymod"));
    }
}

