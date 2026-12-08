//! `sync-playwright`: sets `playwright-core` of the Playwright server image and the tag and digest
//! of its base image (`playwright_base` in `MODULE.bazel`) to the driver version of the locked
//! `playwright-rs`, so that the browser server and the e2e driver run the same Playwright. Renovate
//! runs it after bumping `playwright-rs` (`postUpgradeTasks` in `renovate.json`); it does not
//! update `playwright-core` or the base image on its own.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;

const MODULE_PATH: &str = "MODULE.bazel";
const PACKAGE_JSON_PATH: &str = "deploy/images/playwright-server/package.json";
const IMAGE: &str = "playwright_base";
const MANIFEST_URL: &str = "https://mcr.microsoft.com/v2/playwright/manifests";

pub(crate) fn run(root: &Path) -> Result<()> {
    let build_rs = crate_dir(root)?.join("build.rs");
    let version = driver_version(&read(&build_rs)?)?;
    let digest = image_digest(&version)?;

    let module_path = root.join(MODULE_PATH);
    let module = update_module(&read(&module_path)?, &version, &digest)?;
    let package_path = root.join(PACKAGE_JSON_PATH);
    let package = update_package_json(&read(&package_path)?, &version)?;
    write(&module_path, &module)?;
    write(&package_path, &package)
}

/// `PLAYWRIGHT_VERSION` in the `build.rs` of `playwright-rs` (the driver it downloads).
fn driver_version(build_rs: &str) -> Result<String> {
    build_rs
        .lines()
        .find_map(|l| {
            l.strip_prefix("const PLAYWRIGHT_VERSION: &str = \"")?
                .strip_suffix("\";")
        })
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("no PLAYWRIGHT_VERSION in the build.rs of playwright-rs"))
}

/// Replaces `tag` and `digest` inside the `pull(...)` block of `playwright_base`.
fn update_module(module: &str, version: &str, digest: &str) -> Result<String> {
    let mut lines: Vec<String> = module.lines().map(str::to_owned).collect();
    let start = lines
        .iter()
        .position(|l| l.trim() == format!("name = \"{IMAGE}\","))
        .ok_or_else(|| anyhow!("no pull {IMAGE} in {MODULE_PATH}"))?;
    let block = lines.iter_mut().skip(start).take_while(|l| l.trim() != ")");
    let (mut tag, mut dig) = (false, false);
    for line in block {
        let indent = line.len() - line.trim_start().len();
        if line.trim_start().starts_with("tag = ") {
            *line = format!("{:indent$}tag = \"v{version}-noble\",", "");
            tag = true;
        } else if line.trim_start().starts_with("digest = ") {
            *line = format!("{:indent$}digest = \"{digest}\",", "");
            dig = true;
        }
    }
    if !(tag && dig) {
        bail!("pull {IMAGE} in {MODULE_PATH} has no tag or no digest");
    }
    let mut out = lines.join("\n");
    if module.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

/// Replaces the `playwright-core` version, keeping the rest of the file as it is.
fn update_package_json(text: &str, version: &str) -> Result<String> {
    let json: Value = serde_json::from_str(text).context(PACKAGE_JSON_PATH)?;
    let current = json
        .pointer("/dependencies/playwright-core")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("no playwright-core in {PACKAGE_JSON_PATH}"))?;
    Ok(text.replacen(
        &format!("\"playwright-core\": \"{current}\""),
        &format!("\"playwright-core\": \"{version}\""),
        1,
    ))
}

/// Digest of the multi-platform index of `mcr.microsoft.com/playwright:v<version>-noble`.
fn image_digest(version: &str) -> Result<String> {
    let url = format!("{MANIFEST_URL}/v{version}-noble");
    let response = crate::http_agent()
        .head(&url)
        .header("User-Agent", "dark-factory-xtask")
        .header(
            "Accept",
            "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json",
        )
        .call()
        .with_context(|| format!("HEAD {url}"))?;
    let digest = response
        .headers()
        .get("docker-content-digest")
        .and_then(|v| v.to_str().ok());
    check_digest(digest).with_context(|| format!("HEAD {url}"))
}

fn check_digest(digest: Option<&str>) -> Result<String> {
    let digest = digest.ok_or_else(|| anyhow!("no Docker-Content-Digest"))?;
    let hex = digest
        .strip_prefix("sha256:")
        .ok_or_else(|| anyhow!("not a sha256 digest: {digest:?}"))?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("not a sha256 digest: {digest:?}");
    }
    Ok(digest.to_owned())
}

/// Source directory of the locked `playwright-rs` (from `cargo metadata`).
fn crate_dir(root: &Path) -> Result<PathBuf> {
    let output = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
        .args(["metadata", "--quiet", "--format-version", "1", "--locked"])
        .current_dir(root)
        .output()
        .context("run cargo metadata")?;
    if !output.status.success() {
        bail!("cargo metadata failed: {}", output.status);
    }
    let metadata: Value = serde_json::from_slice(&output.stdout).context("cargo metadata")?;
    let manifest = metadata
        .get("packages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|p| p.get("name").and_then(Value::as_str) == Some("playwright-rs"))
        .and_then(|p| p.get("manifest_path"))
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("playwright-rs is not in the output of cargo metadata"))?;
    Path::new(manifest)
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| anyhow!("the manifest of playwright-rs has no directory"))
}

fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| path.display().to_string())
}

fn write(path: &Path, text: &str) -> Result<()> {
    std::fs::write(path, text).with_context(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODULE: &str = r#"pull(
    name = "other_image",
    digest = "sha256:untouched",
    tag = "v1.0.0-noble",
)

pull(
    name = "playwright_base",
    digest = "sha256:old",
    downloader = "bazel",
    registry = "mcr.microsoft.com",
    repository = "playwright",
    tag = "v1.65.1-noble",
)
"#;

    const PACKAGE_JSON: &str = r#"{
  "name": "playwright-server",
  "dependencies": {
    "playwright-core": "1.65.1"
  }
}
"#;

    #[test]
    fn driver_version_is_read_from_build_rs() {
        let build_rs = "use std::env;\n\nconst PLAYWRIGHT_VERSION: &str = \"1.66.0\";\n";
        assert_eq!(driver_version(build_rs).unwrap(), "1.66.0");
        assert!(driver_version("fn main() {}").is_err());
    }

    #[test]
    fn module_gets_tag_and_digest_of_playwright_base_only() {
        let digest = format!("sha256:{}", "a".repeat(64));
        let want = MODULE
            .replace("sha256:old", &digest)
            .replace("v1.65.1-noble", "v1.66.0-noble");
        assert_eq!(update_module(MODULE, "1.66.0", &digest).unwrap(), want);
    }

    #[test]
    fn module_without_playwright_base_fails() {
        let digest = format!("sha256:{}", "a".repeat(64));
        assert!(update_module("pull(\n    name = \"x\",\n)\n", "1.66.0", &digest).is_err());
    }

    #[test]
    fn package_json_gets_the_driver_version() {
        let want = PACKAGE_JSON.replace("\"1.65.1\"", "\"1.66.0\"");
        assert_eq!(update_package_json(PACKAGE_JSON, "1.66.0").unwrap(), want);
        assert!(update_package_json("{}", "1.66.0").is_err());
    }

    #[test]
    fn only_sha256_digests_are_accepted() {
        let digest = format!("sha256:{}", "a".repeat(64));
        assert_eq!(check_digest(Some(&digest)).unwrap(), digest);
        assert!(check_digest(None).is_err());
        assert!(check_digest(Some("sha256:short")).is_err());
        assert!(check_digest(Some("sha512:abc")).is_err());
    }
}
