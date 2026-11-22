//! `luanti_junk_file`: common spam as seen on cdb, that isnt covered by .gitattributes

use std::fs;
use std::path::{Path, PathBuf};

use globset::{Glob, GlobBuilder, GlobMatcher};
use ignore::WalkBuilder;

use super::{Fix, Problem};
use crate::content_type::{self, ContentType};

pub const NAME: &str = "luanti_junk_file";

const NAMES: &[(&str, &str)] = &[
    ("Thumbs.db", "a Windows thumbnail cache"),
    ("ehthumbs.db", "a Windows thumbnail cache"),
    ("desktop.ini", "Windows folder settings"),
    (".DS_Store", "macOS folder settings"),
];

/// extensions, compared ignoring case
const EXTENSIONS: &[(&[&str], &str)] = &[
    (&["bak", "orig", "rej", "tmp", "swp", "swo"], "a backup or temporary file"),
    (
        &["blend", "blend1", "xcf", "psd", "psb", "kra", "ora", "pdn", "aseprite", "ase", "afphoto", "afdesign", "ai", "sai", "clip", "svg"],
        "an image or model project file, Luanti loads textures as PNG, JPEG, BMP or TGA and models as glTF, OBJ, B3D or X",
    ),
    (
        &["wav", "flac", "mp3", "aup", "aup3", "mmpz", "flp", "als", "rpp", "sfk"],
        "an audio file or project, Luanti only loads .ogg sounds",
    ),
    (&["zip", "7z", "rar", "tar", "gz", "tgz", "xz", "bz2"], "an archive"),
];

pub(super) fn check(dir: &Path, kind: ContentType) -> Result<Vec<Problem>, String> {
    let attributes = Attributes::new(dir);
    let gitattributes = outermost_package(dir).join(".gitattributes");
    let mut problems = Vec::new();
    for path in files(dir, kind)? {
        let Some((pattern, what)) = junk(&path) else { continue };
        let relative = path.strip_prefix(dir).unwrap_or(&path);
        if attributes.export_ignored(relative) {
            continue;
        }
        let mut fix = Fix::default();
        fix.append_line(&gitattributes, format!("{pattern} export-ignore"));
        let message = format!("{what}, add `{pattern} export-ignore` to .gitattributes to leave it out of releases");
        problems.push(Problem { path, message, fix: Some(fix) });
    }
    Ok(problems)
}

fn junk(path: &Path) -> Option<(String, &'static str)> {
    let name = path.file_name()?.to_string_lossy();
    if let Some((name, what)) = NAMES.iter().find(|(n, _)| *n == name) {
        return Some(((*name).to_owned(), what));
    }
    if name.starts_with("._") {
        return Some(("._*".to_owned(), "macOS file metadata"));
    }
    if name.ends_with('~') {
        return Some(("*~".to_owned(), "a backup or temporary file"));
    }
    let extension = path.extension()?.to_string_lossy();
    let (_, what) = EXTENSIONS.iter().find(|(extensions, _)| extensions.iter().any(|e| extension.eq_ignore_ascii_case(e)))?;
    Some((format!("*.{extension}"), what))
}

fn outermost_package(dir: &Path) -> &Path {
    dir.ancestors()
        .skip(1)
        .filter(|ancestor| {
            let ancestor = if ancestor.as_os_str().is_empty() { Path::new(".") } else { ancestor };
            matches!(content_type::detect(ancestor), ContentType::Game | ContentType::Modpack)
        })
        .last()
        .unwrap_or(dir)
}

fn files(dir: &Path, kind: ContentType) -> Result<Vec<PathBuf>, String> {
    let root = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
    let package = root.to_path_buf();
    let walker = WalkBuilder::new(root)
        .standard_filters(true)
        .hidden(false)
        .require_git(false)
        .filter_entry(move |entry| {
            let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
            if !is_dir || entry.depth() == 0 {
                return true;
            }
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            !hidden && !super::minetest_domain::is_child_package(entry.path(), &package, kind)
        })
        .build();
    let mut files = Vec::new();
    for entry in walker {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_type().is_some_and(|t| t.is_file()) {
            let path = entry.into_path();
            files.push(match path.strip_prefix(".") {
                Ok(relative) if dir.as_os_str().is_empty() => relative.to_path_buf(),
                _ => path,
            });
        }
    }
    files.sort();
    Ok(files)
}

struct Attributes {
    package: PathBuf,
    above: Vec<(PathBuf, Vec<AttributeRule>)>,
}

struct AttributeRule {
    matcher: GlobMatcher,
    basename: bool,
    ignore: bool,
}

impl Attributes {
    fn new(dir: &Path) -> Attributes {
        let dot = |path: &Path| if path.as_os_str().is_empty() { PathBuf::from(".") } else { path.to_path_buf() };
        let package = dot(dir);
        let mut files = Vec::new();
        if let Ok(absolute) = package.canonicalize()
            && !absolute.join(".git").exists()
        {
            let mut above: Vec<PathBuf> = Vec::new();
            let mut in_git = false;
            for ancestor in absolute.ancestors().skip(1) {
                above.push(ancestor.to_path_buf());
                if ancestor.join(".git").exists() {
                    in_git = true;
                    break;
                }
            }
            if !in_git {
                match dot(outermost_package(dir)).canonicalize() {
                    Ok(outermost) => above.retain(|ancestor| ancestor.starts_with(&outermost)),
                    Err(_) => above.clear(),
                }
            }
            {
                for ancestor in above.iter().rev() {
                    if let Ok(text) = fs::read_to_string(ancestor.join(".gitattributes")) {
                        let base = absolute.strip_prefix(ancestor).map(Path::to_path_buf).unwrap_or_default();
                        files.push((base, parse(&text)));
                    }
                }
            }
        }
        Attributes { package, above: files }
    }

    fn export_ignored(&self, relative: &Path) -> bool {
        let mut ancestors: Vec<&Path> = relative.ancestors().filter(|p| !p.as_os_str().is_empty()).collect();
        ancestors.reverse();
        ancestors.into_iter().any(|path| self.attribute(path))
    }

    fn attribute(&self, relative: &Path) -> bool {
        let mut ignored = false;
        let mut apply = |rules: &[AttributeRule], path: &Path| {
            let name = path.file_name().map(Path::new).unwrap_or(path);
            for rule in rules {
                let target = if rule.basename { name } else { path };
                if rule.matcher.is_match(target) {
                    ignored = rule.ignore;
                }
            }
        };
        for (above, rules) in &self.above {
            apply(rules, &above.join(relative));
        }
        let mut folder = PathBuf::new();
        let mut folders = vec![PathBuf::new()];
        for component in relative.parent().into_iter().flat_map(Path::components) {
            folder.push(component);
            folders.push(folder.clone());
        }
        for folder in folders {
            let Ok(text) = fs::read_to_string(self.package.join(&folder).join(".gitattributes")) else { continue };
            let Ok(inside) = relative.strip_prefix(&folder) else { continue };
            apply(&parse(&text), inside);
        }
        ignored
    }
}

fn parse(text: &str) -> Vec<AttributeRule> {
    let mut rules = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(pattern) = parts.next().filter(|p| !p.starts_with('#')) else { continue };
        let ignore = parts.find_map(|attribute| match attribute {
            "export-ignore" => Some(true),
            "-export-ignore" | "!export-ignore" => Some(false),
            a if a.starts_with("export-ignore=") => Some(true),
            _ => None,
        });
        let Some(ignore) = ignore else { continue };
        let anchored = pattern.strip_prefix('/');
        let pattern = anchored.unwrap_or(pattern);
        let basename = anchored.is_none() && !pattern.contains('/');
        let glob = GlobBuilder::new(pattern).literal_separator(true).build().or_else(|_| Glob::new(&globset::escape(pattern)));
        if let Ok(glob) = glob {
            rules.push(AttributeRule { matcher: glob.compile_matcher(), basename, ignore });
        }
    }
    rules
}

#[cfg(test)]
mod tests {
    use super::check;
    use crate::content_type::ContentType;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn dir_with(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flint-junk-{name}"));
        let _ = fs::remove_dir_all(&dir);
        for (path, contents) in files {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        dir
    }

    fn junk(dir: &Path, kind: ContentType) -> Vec<(String, String)> {
        check(dir, kind)
            .unwrap()
            .into_iter()
            .map(|p| {
                let path = p.path.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
                let pattern = p.message.split('`').nth(1).unwrap().to_owned();
                (path, pattern)
            })
            .collect()
    }

    #[test]
    fn junk_is_found() {
        let dir = dir_with(
            "found",
            &[
                ("mod.conf", "name = a\n"),
                ("init.lua", ""),
                ("textures/a.png", ""),
                ("textures/src/a.XCF", ""),
                ("models/a.blend", ""),
                ("models/a.blend1", ""),
                ("sounds/a.ogg", ""),
                ("sounds/raw/a.wav", ""),
                ("Thumbs.db", ""),
                (".DS_Store", ""),
                ("init.lua~", ""),
                ("._init.lua", ""),
                (".git/x.zip", ""),
                (".github/x.psd", ""),
            ],
        );
        assert_eq!(
            junk(&dir, ContentType::Mod),
            [
                (".DS_Store", ".DS_Store export-ignore"),
                ("._init.lua", "._* export-ignore"),
                ("Thumbs.db", "Thumbs.db export-ignore"),
                ("init.lua~", "*~ export-ignore"),
                ("models/a.blend", "*.blend export-ignore"),
                ("models/a.blend1", "*.blend1 export-ignore"),
                ("sounds/raw/a.wav", "*.wav export-ignore"),
                ("textures/src/a.XCF", "*.XCF export-ignore"),
            ]
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
        );
    }

    #[test]
    fn export_ignored_and_gitignored_files_are_fine() {
        let dir = dir_with(
            "ignored",
            &[
                ("mod.conf", "name = a\n"),
                (".gitattributes", "* text=auto eol=lf\n.* export-ignore\n*.blend export-ignore\n/sources export-ignore\nmodels/*.wav export-ignore\n*.xcf -export-ignore\n"),
                (".gitignore", "*.kra\n"),
                ("models/a.blend", ""),
                ("models/b.wav", ""),
                ("sources/a.psd", ""),
                ("sources/deep/b.psd", ""),
                ("textures/a.kra", ""),
                ("textures/a.xcf", ""),
                ("textures/.gitattributes", "*.svg export-ignore\n"),
                ("textures/icon.svg", ""),
                (".DS_Store", ""),
                ("other/models/c.wav", ""),
            ],
        );
        assert_eq!(
            junk(&dir, ContentType::Mod),
            [("other/models/c.wav", "*.wav export-ignore"), ("textures/a.xcf", "*.xcf export-ignore")]
                .map(|(a, b)| (a.to_owned(), b.to_owned()))
        );
    }

    #[test]
    fn mods_inside_are_left_to_their_own_check() {
        let dir = dir_with("game", &[("game.conf", "title = G\n"), ("art.psd", ""), ("mods/a/mod.conf", "name = a\n"), ("mods/a/b.psd", "")]);
        assert_eq!(junk(&dir, ContentType::Game), [("art.psd".to_owned(), "*.psd export-ignore".to_owned())]);
        assert_eq!(junk(&dir.join("mods/a"), ContentType::Mod), [("b.psd".to_owned(), "*.psd export-ignore".to_owned())]);
    }

    #[test]
    fn fix_goes_in_the_outermost_package() {
        let dir = dir_with("outermost", &[("game.conf", "title = G
"), ("mods/pack/modpack.conf", ""), ("mods/pack/a/mod.conf", "name = a
"), ("mods/pack/a/b.psd", "")]);
        let problems = check(&dir.join("mods/pack/a"), ContentType::Mod).unwrap();
        for problem in problems {
            problem.fix.unwrap().apply().unwrap();
        }
        assert_eq!(fs::read_to_string(dir.join(".gitattributes")).unwrap(), "*.psd export-ignore
");
        assert!(!dir.join("mods/pack/a/.gitattributes").exists());
    }

    #[test]
    fn fix_adds_export_ignore() {
        let dir = dir_with("fix", &[("mod.conf", "name = a\n"), (".gitattributes", "* text=auto eol=lf"), ("a.psd", ""), ("b.psd", ""), ("Thumbs.db", "")]);
        for problem in check(&dir, ContentType::Mod).unwrap() {
            problem.fix.unwrap().apply().unwrap();
        }
        assert_eq!(
            fs::read_to_string(dir.join(".gitattributes")).unwrap(),
            "* text=auto eol=lf\nThumbs.db export-ignore\n*.psd export-ignore\n"
        );
        assert!(check(&dir, ContentType::Mod).unwrap().is_empty());
        assert!(dir.join("a.psd").exists());
    }
}
