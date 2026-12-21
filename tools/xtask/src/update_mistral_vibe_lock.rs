//! `update-mistral-vibe-lock`: rewrites `deploy/images/mistral-vibe-harness/requirements.lock`
//! for the `VIBE_VERSION` in `MODULE.bazel`. It runs the Bazel target `:update_lock` (pip
//! download per platform with the exec python-build-standalone, so no host Python is needed),
//! checks that both platforms resolve the same package set, resolves the wheel URLs through the
//! `PyPI` JSON API and writes the lock: both hashes per wheel (amd64 first, then arm64; a
//! pure-Python wheel has one) and the wheel URLs as a trailing comment, which the module
//! extension in `extensions.bzl` reads to declare the `http_file` repositories. Renovate runs it
//! after bumping `VIBE_VERSION` (`postUpgradeTasks` in `renovate.json`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const LOCK_PATH: &str = "deploy/images/mistral-vibe-harness/requirements.lock";
const MODULE_PATH: &str = "MODULE.bazel";
const TARGET: &str = "//deploy/images/mistral-vibe-harness:update_lock";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arch {
    Amd64,
    Arm64,
    Any,
}

#[derive(Debug, Clone)]
struct Wheel {
    filename: String,
    arch: Arch,
    sha256: String,
}

#[derive(Debug)]
struct Package {
    name: String,
    version: String,
    amd64: Wheel,
    arm64: Wheel,
}

#[derive(Deserialize)]
struct PypiRelease {
    urls: Vec<PypiFile>,
}

#[derive(Deserialize)]
struct PypiFile {
    url: String,
    digests: PypiDigests,
}

#[derive(Deserialize)]
struct PypiDigests {
    sha256: String,
}

pub(crate) fn run(root: &Path) -> Result<()> {
    let version = vibe_version(&std::fs::read_to_string(root.join(MODULE_PATH))?)?;
    // A unique download directory per run; tempfile removes it on drop.
    let out = tempfile::tempdir().context("create the download directory")?;
    update(root, out.path(), &version)
}

fn update(root: &Path, out: &Path, version: &str) -> Result<()> {
    // `--bazelrc=.bazelrc.agents` is checked in and additive to the workspace .bazelrc; agent
    // sandboxes need it (HOME under the workspace), runners tolerate it.
    let status = Command::new("bazel")
        .args(["--bazelrc=.bazelrc.agents", "run", TARGET, "--"])
        .arg(out)
        .current_dir(root)
        .status()
        .context("start bazel run")?;
    if !status.success() {
        bail!("bazel run {TARGET} failed: pip download did not complete");
    }
    let packages = packages(out)?;
    let lines = lock_lines(&packages, &|name, version| pypi_urls(name, version))?;
    let lock = render_lock(version, &lines);
    let path = root.join(LOCK_PATH);
    std::fs::write(&path, lock).with_context(|| path.display().to_string())?;
    Ok(())
}

fn vibe_version(module: &str) -> Result<String> {
    module
        .lines()
        .find_map(|l| l.strip_prefix("VIBE_VERSION = \"")?.strip_suffix('"'))
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("no VIBE_VERSION in {MODULE_PATH}"))
}

/// PEP 503 normalization: lowercase, runs of `-_.` collapse to one `-`.
fn normalize(name: &str) -> String {
    let mut out = String::new();
    let mut pending_sep = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            if pending_sep && !out.is_empty() {
                out.push('-');
            }
            pending_sep = false;
            out.push(c.to_ascii_lowercase());
        } else {
            pending_sep = true;
        }
    }
    out
}

/// Parses a wheel filename into (normalized name, version, arch). The name and version
/// components carry no `-` (escaped as `_`); an optional build tag sits between version and the
/// python tag, so the platform tag is the last component.
fn parse_wheel_filename(filename: &str) -> Result<(String, String, Arch)> {
    let stem = filename
        .strip_suffix(".whl")
        .ok_or_else(|| anyhow!("not a wheel filename: {filename}"))?;
    let parts: Vec<&str> = stem.split('-').collect();
    if parts.len() < 5 {
        bail!("bad wheel filename: {filename}");
    }
    let platform = parts.last().ok_or_else(|| anyhow!("bad wheel filename: {filename}"))?;
    let arch = if platform.contains("x86_64") {
        Arch::Amd64
    } else if platform.contains("aarch64") {
        Arch::Arm64
    } else if *platform == "any" {
        Arch::Any
    } else {
        bail!("cannot classify the platform tag of {filename}");
    };
    let name = parts.first().ok_or_else(|| anyhow!("bad wheel filename: {filename}"))?;
    let version = parts.get(1).ok_or_else(|| anyhow!("bad wheel filename: {filename}"))?;
    Ok((normalize(name), (*version).to_owned(), arch))
}

fn sha256_file(path: &Path) -> Result<String> {
    use std::fmt::Write as _;
    let bytes = std::fs::read(path).with_context(|| path.display().to_string())?;
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(64);
    for b in &digest {
        write!(out, "{b:02x}").expect("writing to a String cannot fail");
    }
    Ok(out)
}

/// The wheels of one download directory, by (name, version). Two wheels of the same package in
/// one directory cannot be represented in the lock.
fn collect(dir: &Path) -> Result<BTreeMap<(String, String), Wheel>> {
    let mut wheels = BTreeMap::new();
    for entry in std::fs::read_dir(dir).with_context(|| dir.display().to_string())? {
        let entry = entry?;
        let filename = entry.file_name().to_string_lossy().into_owned();
        // Wheel filenames are lowercase; anything else in the download directory is ignored.
        #[expect(
            clippy::case_sensitive_file_extension_comparisons,
            reason = "wheel filenames always end in lowercase .whl"
        )]
        if !filename.ends_with(".whl") {
            continue;
        }
        let (name, version, arch) = parse_wheel_filename(&filename)?;
        let key = (name, version);
        if wheels.contains_key(&key) {
            bail!("two wheels for {} {} in {}", key.0, key.1, dir.display());
        }
        wheels.insert(
            key,
            Wheel {
                sha256: sha256_file(&entry.path())?,
                filename,
                arch,
            },
        );
    }
    Ok(wheels)
}

/// Pairs the wheels of both platform directories into packages; fails when the two platforms
/// resolved different package sets.
fn packages(out: &Path) -> Result<Vec<Package>> {
    let amd64 = collect(&out.join("amd64"))?;
    let arm64 = collect(&out.join("arm64"))?;
    let keys_a: BTreeSet<_> = amd64.keys().collect();
    let keys_b: BTreeSet<_> = arm64.keys().collect();
    if keys_a != keys_b {
        let only_a: Vec<_> = keys_a.difference(&keys_b).collect();
        let only_b: Vec<_> = keys_b.difference(&keys_a).collect();
        bail!(
            "the platforms resolved different package sets: only amd64: {only_a:?}, only arm64: {only_b:?}"
        );
    }
    let mut packages = Vec::new();
    for (key, a) in &amd64 {
        let Some(b) = arm64.get(key) else {
            bail!("{} {} is missing in the arm64 download", key.0, key.1);
        };
        if !matches!(a.arch, Arch::Amd64 | Arch::Any) {
            bail!("{} is a {:?} wheel in the amd64 download", a.filename, a.arch);
        }
        if !matches!(b.arch, Arch::Arm64 | Arch::Any) {
            bail!("{} is a {:?} wheel in the arm64 download", b.filename, b.arch);
        }
        packages.push(Package {
            name: key.0.clone(),
            version: key.1.clone(),
            amd64: a.clone(),
            arm64: b.clone(),
        });
    }
    Ok(packages)
}

/// The `PyPI` JSON API of one release: wheel sha256 to file URL.
fn pypi_urls(name: &str, version: &str) -> Result<BTreeMap<String, String>> {
    let url = format!("https://pypi.org/pypi/{name}/{version}/json");
    let release: PypiRelease = crate::get(&url)?.body_mut().read_json()?;
    Ok(release
        .urls
        .into_iter()
        .map(|f| (f.digests.sha256, f.url))
        .collect())
}

/// Maps a package (name, version) to its wheel sha256 -> URL: the `PyPI` JSON API in production,
/// a stub index in tests.
type UrlIndex<'a> = &'a dyn Fn(&str, &str) -> Result<BTreeMap<String, String>>;

/// Renders the lock lines (without the header), sorted. `urls` resolves the wheel URLs.
fn lock_lines(packages: &[Package], urls: UrlIndex<'_>) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    for p in packages {
        let urls = urls(&p.name, &p.version)?;
        let url_of = |wheel: &Wheel| -> Result<String> {
            urls.get(&wheel.sha256).cloned().ok_or_else(|| {
                anyhow!(
                    "no wheel URL for {} {} sha256 {} (file {})",
                    p.name,
                    p.version,
                    wheel.sha256,
                    wheel.filename
                )
            })
        };
        let line = if p.amd64.sha256 == p.arm64.sha256 {
            format!(
                "{}=={} --hash=sha256:{}  # {}",
                p.name,
                p.version,
                p.amd64.sha256,
                url_of(&p.amd64)?
            )
        } else {
            format!(
                "{}=={} --hash=sha256:{} --hash=sha256:{}  # {} {}",
                p.name,
                p.version,
                p.amd64.sha256,
                p.arm64.sha256,
                url_of(&p.amd64)?,
                url_of(&p.arm64)?
            )
        };
        lines.push(line);
    }
    lines.sort();
    Ok(lines)
}

fn render_lock(version: &str, lines: &[String]) -> String {
    let mut out = format!(
        "# Hash-locked wheels of mistral-vibe {version} for CPython 3.13, linux x86_64 and aarch64 (glibc, manylinux).\n\
         # Regenerate: cargo xtask update-mistral-vibe-lock (pip download per platform with the exec\n\
         # python-build-standalone, wheel URLs from the PyPI JSON API). Do not edit by hand.\n\
         # Line format: name==version --hash=sha256:<amd64> [--hash=sha256:<arm64>]  # <url-amd64> [<url-arm64>]\n\
         # A pure-Python wheel (the same file on both platforms) has one hash and one URL.\n"
    );
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wheel(filename: &str, sha256: &str, arch: Arch) -> Wheel {
        Wheel {
            filename: filename.to_owned(),
            arch,
            sha256: sha256.to_owned(),
        }
    }

    fn package(name: &str, version: &str, a: Wheel, b: Wheel) -> Package {
        Package {
            name: name.to_owned(),
            version: version.to_owned(),
            amd64: a,
            arm64: b,
        }
    }

    #[test]
    fn wheel_filenames_parse_into_name_version_arch() {
        assert_eq!(
            parse_wheel_filename("agent_client_protocol-1.0.0-py3-none-any.whl").unwrap(),
            ("agent-client-protocol".to_owned(), "1.0.0".to_owned(), Arch::Any)
        );
        assert_eq!(
            parse_wheel_filename(
                "brotli-1.2.1-cp313-cp313-manylinux2014_x86_64.manylinux_2_17_x86_64.whl"
            )
            .unwrap(),
            ("brotli".to_owned(), "1.2.1".to_owned(), Arch::Amd64)
        );
        assert_eq!(
            parse_wheel_filename("pydantic_core-2.50.4-cp313-cp313-manylinux_2_28_aarch64.whl")
                .unwrap(),
            ("pydantic-core".to_owned(), "2.50.4".to_owned(), Arch::Arm64)
        );
        // An optional build tag sits between version and python tag.
        assert_eq!(
            parse_wheel_filename("foo-1.0-1-py3-none-any.whl").unwrap(),
            ("foo".to_owned(), "1.0".to_owned(), Arch::Any)
        );
        assert!(parse_wheel_filename("foo-1.0.tar.gz").is_err());
        assert!(parse_wheel_filename("foo-1.0-py3-none-win_amd64.whl").is_err());
        assert!(parse_wheel_filename("foo.whl").is_err());
    }

    #[test]
    fn normalize_collapses_separator_runs() {
        assert_eq!(normalize("Jaraco.Classes"), "jaraco-classes");
        assert_eq!(normalize("pydantic_core"), "pydantic-core");
        assert_eq!(normalize("zope.interface"), "zope-interface");
        assert_eq!(normalize("mistralai-vibe-harness"), "mistralai-vibe-harness");
    }

    #[test]
    fn package_sets_must_match() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("amd64");
        let b = temp.path().join("arm64");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("foo-1.0-py3-none-any.whl"), b"a").unwrap();
        std::fs::write(b.join("foo-1.0-py3-none-any.whl"), b"a").unwrap();
        std::fs::write(b.join("bar-2.0-py3-none-any.whl"), b"b").unwrap();
        let err = packages(temp.path()).unwrap_err();
        assert!(
            err.to_string().contains("different package sets"),
            "{err}"
        );
    }

    #[test]
    fn two_wheels_of_one_package_in_a_directory_fail() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("amd64");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(a.join("foo-1.0-py3-none-any.whl"), b"a").unwrap();
        std::fs::write(a.join("foo-2.0-py3-none-any.whl"), b"b").unwrap();
        // Different versions are separate packages and fine.
        std::fs::write(a.join("foo-1.0-cp313-cp313-manylinux_2_28_x86_64.whl"), b"c").unwrap();
        assert!(collect(&a).is_err());
    }

    #[test]
    fn lock_lines_carry_hashes_and_urls() {
        let packages = vec![
            package(
                "brotli",
                "1.2.1",
                wheel("brotli-1.2.1-cp313-cp313-manylinux_2_28_x86_64.whl", "aa", Arch::Amd64),
                wheel("brotli-1.2.1-cp313-cp313-manylinux_2_28_aarch64.whl", "bb", Arch::Arm64),
            ),
            package(
                "certifi",
                "2026.10.19",
                wheel("certifi-2026.10.19-py3-none-any.whl", "cc", Arch::Any),
                wheel("certifi-2026.10.19-py3-none-any.whl", "cc", Arch::Any),
            ),
        ];
        let stub = |name: &str, _version: &str| -> Result<BTreeMap<String, String>> {
            Ok(BTreeMap::from([
                ("aa".to_owned(), format!("https://example.test/{name}/a.whl")),
                ("bb".to_owned(), format!("https://example.test/{name}/b.whl")),
                ("cc".to_owned(), format!("https://example.test/{name}/c.whl")),
            ]))
        };
        let lines = lock_lines(&packages, &stub).unwrap();
        assert_eq!(
            lines,
            [
                "brotli==1.2.1 --hash=sha256:aa --hash=sha256:bb  # https://example.test/brotli/a.whl https://example.test/brotli/b.whl",
                "certifi==2026.10.19 --hash=sha256:cc  # https://example.test/certifi/c.whl",
            ]
        );
    }

    #[test]
    fn a_hash_without_a_wheel_url_fails() {
        let packages = vec![package(
            "brotli",
            "1.2.1",
            wheel("brotli-1.2.1-cp313-cp313-manylinux_2_28_x86_64.whl", "aa", Arch::Amd64),
            wheel("brotli-1.2.1-cp313-cp313-manylinux_2_28_aarch64.whl", "bb", Arch::Arm64),
        )];
        let stub = |_name: &str, _version: &str| -> Result<BTreeMap<String, String>> {
            Ok(BTreeMap::from([("aa".to_owned(), "https://example.test/a.whl".to_owned())]))
        };
        let err = lock_lines(&packages, &stub).unwrap_err();
        assert!(err.to_string().contains("no wheel URL"), "{err}");
    }

    #[test]
    fn render_lock_has_header_and_keeps_the_line_order() {
        let lock = render_lock(
            "3.2.4",
            &[
                "a==1 --hash=sha256:aa  # https://x/a.whl".to_owned(),
                "b==2 --hash=sha256:bb  # https://x/b.whl".to_owned(),
            ],
        );
        assert!(lock.starts_with("# Hash-locked wheels of mistral-vibe 3.2.4 "));
        assert!(lock.contains("# Line format: name==version"));
        let body: Vec<&str> = lock.lines().filter(|l| !l.starts_with('#')).collect();
        assert_eq!(body.len(), 2);
        assert!(lock.ends_with('\n'));
        assert!(lock.find("a==1").unwrap() < lock.find("b==2").unwrap());
    }

    #[test]
    fn vibe_version_is_read_from_the_module() {
        assert_eq!(
            vibe_version("VIBE_VERSION = \"3.2.4\"\n").unwrap(),
            "3.2.4"
        );
        assert!(vibe_version("").is_err());
    }

    #[test]
    fn collect_hashes_wheel_files() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("foo-1.0-py3-none-any.whl"), b"hello").unwrap();
        let wheels = collect(temp.path()).unwrap();
        let wheel = &wheels[&("foo".to_owned(), "1.0".to_owned())];
        assert_eq!(
            wheel.sha256,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert_eq!(wheel.arch, Arch::Any);
    }

    #[test]
    fn pypi_release_deserializes() {
        let body = r#"{"urls": [{"url": "https://x/a.whl", "digests": {"sha256": "aa"}}]}"#;
        let release: PypiRelease = serde_json::from_str(body).unwrap();
        assert_eq!(release.urls[0].digests.sha256, "aa");
        assert_eq!(release.urls[0].url, "https://x/a.whl");
    }
}
