//! `flint update`: replaces current flint with latest

use std::io::Cursor;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

use crate::convert::schematic::zip;

const RELEASE_URL: &str = "https://github.com/luanti-org/flint/releases/download/dev";
const CURRENT: &str = env!("FLINT_GIT_HASH");
const TARGET: &str = env!("FLINT_TARGET");
// the archives are a few MB, this only guards against a broken server sending forever
const MAX_DOWNLOAD: u64 = 256 << 20;

pub fn run(check: bool, force: bool) -> Result<(), String> {
    let agent = agent();

    // COMMIT is added last, so check that it exists to avoid trying to update to a build that isn't ready yet
    let latest = text(&agent, "COMMIT")?;
    let latest = latest.trim();
    let short = latest.get(..7).filter(|_| latest.chars().all(|c| c.is_ascii_hexdigit()));
    let Some(latest) = short else {
        return Err(format!("the dev release's COMMIT file is broken: `{latest}`"));
    };

    if CURRENT == latest && !force {
        println!("flint is up to date ({CURRENT})");
        return Ok(());
    }
    if check {
        return Err(format!("an update is available: {CURRENT} -> {latest}"));
    }
    if CURRENT == "unknown" && !force {
        return Err("this flint wasn't built from a git checkout, so it can't tell if it's up to date. \
                    pass --force to replace it with the dev build anyway"
            .to_string());
    }

    let archive_name = if TARGET.contains("windows") {
        format!("flint-{TARGET}.zip")
    } else {
        format!("flint-{TARGET}.tar.xz")
    };
    println!("downloading {archive_name} ({latest})");
    let archive = download(&agent, &archive_name).map_err(|e| {
        format!("{e}. there may be no dev build for {TARGET}, see {RELEASE_URL}")
    })?;
    verify(&archive_name, &archive, &text(&agent, "SHA256SUMS")?)?;
    let binary = extract(&archive_name, &archive)?;

    let new = write_temp(&binary)?;
    let result = check_runs(&new, latest).and_then(|()| {
        self_replace::self_replace(&new).map_err(|e| {
            let exe = std::env::current_exe().map(|p| p.display().to_string());
            format!("cannot replace {}: {e}", exe.as_deref().unwrap_or("flint"))
        })
    });
    let _ = std::fs::remove_file(&new);
    result?;

    println!("updated flint from {CURRENT} to {latest}");
    Ok(())
}

fn agent() -> Agent {
    // ring rather than rustls' default aws-lc-rs, which needs cmake and nasm to cross compile.
    // it's deprecated for lacking post-quantum key exchange, we use checksums
    #[allow(deprecated)]
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    Agent::config_builder()
        .user_agent(format!("flint/{}", env!("CARGO_PKG_VERSION")))
        .timeout_global(Some(Duration::from_secs(300)))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(crypto)
                .build(),
        )
        .build()
        .new_agent()
}

fn download(agent: &Agent, name: &str) -> Result<Vec<u8>, String> {
    let url = format!("{RELEASE_URL}/{name}");
    let mut response = agent.get(&url).call().map_err(|e| format!("cannot download {url}: {e}"))?;
    response
        .body_mut()
        .with_config()
        .limit(MAX_DOWNLOAD)
        .read_to_vec()
        .map_err(|e| format!("cannot download {url}: {e}"))
}

fn text(agent: &Agent, name: &str) -> Result<String, String> {
    String::from_utf8(download(agent, name)?).map_err(|_| format!("the dev release's {name} isn't text"))
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// checks the archive against the `sha256sum` output the workflow uploads
fn verify(name: &str, data: &[u8], sums: &str) -> Result<(), String> {
    let expected = sums
        .lines()
        .find_map(|line| {
            let (hash, file) = line.split_once(char::is_whitespace)?;
            // sha256sum marks binary mode with a `*` before the name
            (file.trim_start().trim_start_matches('*') == name).then_some(hash)
        })
        .ok_or_else(|| format!("{name} isn't in the dev release's SHA256SUMS"))?;
    if !expected.eq_ignore_ascii_case(&sha256_hex(data)) {
        // the release may have been updated between the downloads
        return Err(format!("{name} doesn't match its checksum, try again in a few minutes"));
    }
    Ok(())
}

/// finds the binary in the archive, which the workflow packs as `flint-<target>/flint[.exe]`
fn extract(name: &str, archive: &[u8]) -> Result<Vec<u8>, String> {
    let exe = if TARGET.contains("windows") { "flint.exe" } else { "flint" };
    let files = if name.ends_with(".zip") {
        zip::read(archive).map_err(|e| format!("{name}: {e}"))?
    } else {
        let mut tar = Vec::new();
        lzma_rs::xz_decompress(&mut Cursor::new(archive), &mut tar).map_err(|e| format!("{name}: {e}"))?;
        untar(&tar).map_err(|e| format!("{name}: {e}"))?
    };
    files
        .into_iter()
        .find(|(path, _)| path.rsplit('/').next() == Some(exe))
        .map(|(_, data)| data)
        .ok_or_else(|| format!("{name} has no {exe} in it"))
}

fn untar(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut files = Vec::new();
    let mut at = 0;
    while let Some(header) = data.get(at..at + 512) {
        if header.iter().all(|&b| b == 0) {
            break;
        }
        let field = |range: std::ops::Range<usize>| {
            let bytes = &header[range];
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            String::from_utf8_lossy(&bytes[..end]).into_owned()
        };
        let size = field(124..136);
        let size = usize::from_str_radix(size.trim(), 8).map_err(|_| "the tar is broken")?;
        let mut name = field(0..100);
        if &header[257..262] == b"ustar" {
            let prefix = field(345..500);
            if !prefix.is_empty() {
                name = format!("{prefix}/{name}");
            }
        }
        let start = at + 512;
        let contents = data.get(start..start + size).ok_or("the tar is cut off")?;
        if matches!(header[156], b'0' | 0) {
            files.push((name, contents.to_vec()));
        }
        at = start + size.div_ceil(512) * 512;
    }
    Ok(files)
}

fn write_temp(binary: &[u8]) -> Result<PathBuf, String> {
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|e| format!("cannot find where flint is installed: {e}"))?;
    let dir = exe.parent().ok_or("cannot find where flint is installed")?;
    let suffix = if TARGET.contains("windows") { ".exe" } else { "" };
    let path = dir.join(format!(".flint-update-{}{suffix}", std::process::id()));
    std::fs::write(&path, binary).map_err(|e| {
        format!("cannot write {}: {e}. flint's folder may need more permissions, e.g. `sudo flint update`", path.display())
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("cannot make {} executable: {e}", path.display()))?;
    }
    Ok(path)
}

/// check new one before replacing, so we dont end up in a broken state
fn check_runs(new: &PathBuf, latest: &str) -> Result<(), String> {
    let output = Command::new(new)
        .arg("version")
        .output()
        .map_err(|e| format!("the downloaded flint doesn't run: {e}"))?;
    let version = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || !version.contains(latest) {
        return Err(format!("the downloaded flint isn't the expected build, it reports `{}`", version.trim()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tar_entry(name: &str, kind: u8, contents: &[u8]) -> Vec<u8> {
        let mut header = vec![0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        let size = format!("{:011o}\0", contents.len());
        header[124..136].copy_from_slice(size.as_bytes());
        header[156] = kind;
        header[257..263].copy_from_slice(b"ustar\0");
        let mut entry = header;
        entry.extend_from_slice(contents);
        entry.resize(entry.len().div_ceil(512) * 512, 0);
        entry
    }

    #[test]
    fn untar_reads_files_and_skips_directories() {
        let mut tar = tar_entry("flint-x/", b'5', b"");
        tar.extend(tar_entry("flint-x/README.md", b'0', b"readme"));
        tar.extend(tar_entry("flint-x/flint", b'0', &[7; 600]));
        tar.extend([0; 1024]);
        let files = untar(&tar).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0], ("flint-x/README.md".to_owned(), b"readme".to_vec()));
        assert_eq!(files[1].0, "flint-x/flint");
        assert_eq!(files[1].1, vec![7; 600]);
    }

    #[test]
    fn untar_rejects_cut_off() {
        let tar = tar_entry("flint", b'0', &[1; 600]);
        assert!(untar(&tar[..700]).is_err());
    }

    #[test]
    fn verify_checks_hash() {
        let data = b"archive";
        let sums = format!("{}  other.zip\n{}  a.tar.xz\n", "0".repeat(64), sha256_hex(data));
        assert!(verify("a.tar.xz", data, &sums).is_ok());
        assert!(verify("a.tar.xz", b"changed", &sums).is_err());
        assert!(verify("missing.zip", data, &sums).is_err());
        let binary_mode = format!("{} *a.tar.xz\n", sha256_hex(data));
        assert!(verify("a.tar.xz", data, &binary_mode).is_ok());
    }
}
