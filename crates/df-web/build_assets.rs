//! Staging of the web assets, shared by `build.rs` and (through `#[path]`, for its tests) the
//! library. It reads no process state: `build.rs` fills a [`Config`] and prints the [`Report`].
//!
//! For the scripts and the stylesheet each, in this order: the output Bazel built
//! (`WEB_SCRIPTS`, `TAILWIND_APP_CSS`), the tool (`SWC_BIN` / `TAILWIND_BIN`, otherwise `PATH`),
//! otherwise a warning and nothing embedded. A tool that runs and fails is an error. With
//! `DF_WEB_REQUIRE_ASSETS=1` (Bazel) a missing tool is an error too. A `WEB_SCRIPTS` that lists
//! no file is an error.
//!
//! The third-party scripts (`VENDOR`) come from the npm packages pinned in `package.json` and
//! `pnpm-lock.yaml`: Bazel's files (`VENDOR_SCRIPTS`), otherwise `node_modules` of the crate
//! (`pnpm install --frozen-lockfile`). They are staged all or none.
//!
//! The editor bundle (`editor.js`, the one bundled script) is the output Bazel built
//! (`EDITOR_BUNDLE`), otherwise `esbuild` (`ESBUILD_BIN`, otherwise `PATH`) bundles
//! `editor/markdown-editor.ts` when the `CodeMirror` packages (`EDITOR_PACKAGES`) are installed in
//! `node_modules`. A missing tool or package is a warning that names it and no `df_web_editor`
//! cfg; with `DF_WEB_REQUIRE_ASSETS=1` it is an error.

use std::env;
use std::error::Error;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// A tool that compiles one kind of asset.
pub(crate) struct Tool {
    /// What to run: the value of the override variable, or the program name to look up in `PATH`.
    pub(crate) program: PathBuf,
    /// The environment variable that set `program`; `None` for a `PATH` lookup.
    pub(crate) override_var: Option<&'static str>,
}

pub(crate) struct Config {
    pub(crate) manifest_dir: PathBuf,
    pub(crate) require_assets: bool,
    /// Bazel's compiled scripts.
    pub(crate) web_scripts: Option<Vec<PathBuf>>,
    /// Bazel's compiled stylesheet.
    pub(crate) tailwind_app_css: Option<PathBuf>,
    /// Bazel's files of the npm packages of [`VENDOR`].
    pub(crate) vendor_scripts: Option<Vec<PathBuf>>,
    /// Bazel's bundled editor.
    pub(crate) editor_bundle: Option<PathBuf>,
    pub(crate) swc: Tool,
    pub(crate) tailwind: Tool,
    pub(crate) esbuild: Tool,
}

/// What `build.rs` has to tell Cargo.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Report {
    /// Asset kinds that were compiled, as `rustc-cfg` names.
    pub(crate) cfgs: Vec<&'static str>,
    pub(crate) warnings: Vec<String>,
}

const SCRIPTS: Kind = Kind {
    cfg: "df_web_scripts",
    tool: "swc",
    missing: "the component scripts are",
};
const STYLES: Kind = Kind {
    cfg: "df_web_styles",
    tool: "tailwindcss",
    missing: "the stylesheet is",
};

const EDITOR: Kind = Kind {
    cfg: "df_web_editor",
    tool: "esbuild",
    missing: "the editor bundle is",
};

const VENDOR_CFG: &str = "df_web_vendor";

/// The entry module of the editor bundle.
pub(crate) const EDITOR_ENTRY: &str = "editor/markdown-editor.ts";

/// The `CodeMirror` packages the entry imports, as in `package.json`: all must be installed to
/// bundle it.
pub(crate) const EDITOR_PACKAGES: [&str; 13] = [
    "@codemirror/commands",
    "@codemirror/lang-javascript",
    "@codemirror/lang-json",
    "@codemirror/lang-markdown",
    "@codemirror/lang-python",
    "@codemirror/lang-rust",
    "@codemirror/lang-sql",
    "@codemirror/lang-yaml",
    "@codemirror/language",
    "@codemirror/legacy-modes",
    "@codemirror/state",
    "@codemirror/view",
    "@lezer/highlight",
];

/// The third-party scripts the UI serves: served path, npm package (as in `package.json`) and the
/// file of the published package. htmx and its SSE extension are one package, so they move
/// together. The packages are served as published, without our own minification.
pub(crate) const VENDOR: [(&str, &str, &str); 4] = [
    ("vendor/mermaid.min.js", "mermaid", "dist/mermaid.min.js"),
    ("vendor/htmx.min.js", "htmx.org", "dist/htmx.min.js"),
    ("vendor/hx-sse.min.js", "htmx.org", "dist/ext/hx-sse.min.js"),
    ("vendor/alpine.min.js", "alpinejs", "dist/cdn.min.js"),
];

/// The served path of the htmx bundle: htmx, the `sse-cleanup` extension and `hx-sse` joined
/// into one script. A `defer` script starts htmx on a timer, and that timer can fire while a
/// later script still downloads, so htmx would process the page before `hx-sse` is registered
/// and its `hx-sse:connect` elements would never connect. One file cannot interleave.
/// The parts keep their own served paths, byte for byte.
pub(crate) const HTMX_BUNDLE: &str = "vendor/htmx-bundle.js";

/// The parts of [`HTMX_BUNDLE`], in load order: htmx, the cleanup extension (its hook must
/// register before the one of `hx-sse`), `hx-sse`.
const HTMX_BUNDLE_PARTS: [&str; 3] = [
    "vendor/htmx.min.js",
    "sse-cleanup.js",
    "vendor/hx-sse.min.js",
];

/// Between the parts of [`HTMX_BUNDLE`]: a statement boundary no minified part can run
/// through, on its own lines so the last line comment of a part cannot swallow the next part.
pub(crate) const HTMX_BUNDLE_SEPARATOR: &str = "\n;\n";

/// Bazel's `$(execpaths)` value of `WEB_SCRIPTS`: space-separated paths, each resolved by
/// [`resolve_path`].
pub(crate) fn parse_web_scripts(
    raw: &str,
    manifest_dir: &Path,
    pwd: Option<&Path>,
) -> Vec<PathBuf> {
    raw.split_whitespace()
        .map(|entry| resolve_path(entry, manifest_dir, pwd))
        .collect()
}

/// Bazel passes paths relative to the execroot (`pwd`); `cargo` runs in the manifest directory.
pub(crate) fn resolve_path(raw: &str, manifest_dir: &Path, pwd: Option<&Path>) -> PathBuf {
    let candidate = PathBuf::from(raw);
    if candidate.exists() {
        return candidate;
    }
    if let Some(from_pwd) = pwd.map(|pwd| pwd.join(raw)).filter(|path| path.exists()) {
        return from_pwd;
    }
    manifest_dir.join(raw)
}

/// Files outside the crate whose change must rerun the build script: Bazel's outputs, the
/// override programs, and, for a tool looked up on `PATH`, every readable `PATH` directory, so
/// that installing or updating the tool there is noticed although `PATH` itself is unchanged.
pub(crate) fn rerun_inputs(config: &Config, path: Option<&OsStr>) -> Vec<PathBuf> {
    let mut inputs: Vec<PathBuf> = config.web_scripts.iter().flatten().cloned().collect();
    inputs.extend(config.tailwind_app_css.clone());
    inputs.extend(config.editor_bundle.clone());
    let mut path_lookup = false;
    for (tool, used) in [
        (&config.swc, config.web_scripts.is_none()),
        (&config.tailwind, config.tailwind_app_css.is_none()),
        (&config.esbuild, config.editor_bundle.is_none()),
    ] {
        match (used, tool.override_var) {
            (false, _) => {}
            (true, Some(_)) => inputs.push(tool.program.clone()),
            (true, None) => path_lookup = true,
        }
    }
    if path_lookup {
        // Unreadable directories (`/root/...` in a container) would make Cargo rerun every time.
        for dir in env::split_paths(path.unwrap_or_default()) {
            if fs::read_dir(&dir).is_ok() && !inputs.contains(&dir) {
                inputs.push(dir);
            }
        }
    }
    if let Some(files) = &config.vendor_scripts {
        inputs.extend(files.iter().cloned());
    } else {
        let installed: Vec<PathBuf> = VENDOR
            .iter()
            .map(|(_, package, file)| node_modules_file(config, package, file))
            .collect();
        if installed.iter().all(|file| file.is_file()) {
            inputs.extend(installed);
        } else {
            // Not installed yet: an install anywhere in the crate reruns the build.
            inputs.push(config.manifest_dir.clone());
        }
    }
    if config.editor_bundle.is_none() {
        inputs.push(config.manifest_dir.join(EDITOR_ENTRY));
        if missing_editor_packages(config).is_empty() {
            inputs.extend(EDITOR_PACKAGES.map(|package| editor_package_manifest(config, package)));
        } else {
            inputs.push(config.manifest_dir.clone());
        }
    }
    inputs
}

fn editor_package_manifest(config: &Config, package: &str) -> PathBuf {
    node_modules_file(config, package, "package.json")
}

/// The packages of [`EDITOR_PACKAGES`] that are not installed in `node_modules`.
fn missing_editor_packages(config: &Config) -> Vec<&'static str> {
    EDITOR_PACKAGES
        .into_iter()
        .filter(|package| !editor_package_manifest(config, package).is_file())
        .collect()
}

fn node_modules_file(config: &Config, package: &str, file: &str) -> PathBuf {
    config
        .manifest_dir
        .join("node_modules")
        .join(package)
        .join(file)
}

/// Rebuilds `staged` from `assets/` and the compiled outputs. Whatever an earlier build left
/// there is removed first, so output of a tool that is gone cannot stay embedded.
pub(crate) fn stage_assets(config: &Config, staged: &Path) -> Result<Report> {
    match fs::remove_dir_all(staged) {
        Err(err) if err.kind() != ErrorKind::NotFound => return Err(err.into()),
        _ => {}
    }
    copy_dir_recursive(&config.manifest_dir.join("assets"), staged)?;

    let mut report = Report::default();
    for (kind, built) in [
        (&SCRIPTS, stage_scripts(config, staged)?),
        (&STYLES, stage_styles(config, staged)?),
    ] {
        if built {
            report.cfgs.push(kind.cfg);
        } else if config.require_assets {
            return Err(format!(
                "{} is not available, but DF_WEB_REQUIRE_ASSETS is set",
                kind.tool
            )
            .into());
        } else {
            report.warnings.push(format!(
                "{} not found: {} not embedded and the web UI is incomplete; run `bazel run //:bazel_env` and put .bazel_env/bin on PATH (docs/development.md)",
                kind.tool, kind.missing
            ));
        }
    }
    match stage_editor(config, staged)? {
        None => report.cfgs.push(EDITOR.cfg),
        Some(why) if config.require_assets => {
            return Err(format!("{why}, but DF_WEB_REQUIRE_ASSETS is set").into());
        }
        Some(why) => report.warnings.push(why),
    }
    stage_vendor(config, staged, &mut report)?;
    stage_htmx_bundle(staged)?;
    Ok(report)
}

/// Stages `editor.js`: Bazel's bundle, otherwise the output of `esbuild`. `Ok(Some(why))` when it
/// cannot be built here: the warning names what is missing and how to get it.
fn stage_editor(config: &Config, staged: &Path) -> Result<Option<String>> {
    let out = staged.join("editor.js");
    if let Some(built) = &config.editor_bundle {
        fs::copy(built, &out)?;
        return Ok(None);
    }
    let missing = missing_editor_packages(config);
    if !missing.is_empty() {
        return Ok(Some(format!(
            "CodeMirror packages not found ({}): the editor bundle is not embedded and the editor is off; run `pnpm install --frozen-lockfile` in crates/df-web",
            missing.join(", ")
        )));
    }
    let mut command = Command::new(&config.esbuild.program);
    command
        .current_dir(&config.manifest_dir)
        .arg(EDITOR_ENTRY)
        .args(["--bundle", "--minify", "--format=iife", "--target=es2022"])
        .arg("--log-level=warning")
        .arg(format!("--outfile={}", out.display()));
    if run_tool(&mut command, &EDITOR, &config.esbuild)? {
        return Ok(None);
    }
    Ok(Some(format!(
        "{} not found: {} not embedded and the editor is off; run `bazel run //:bazel_env` and put .bazel_env/bin on PATH, or set ESBUILD_BIN (docs/development.md)",
        EDITOR.tool, EDITOR.missing
    )))
}

/// Copies the third-party scripts to their served paths, all or none.
fn stage_vendor(config: &Config, staged: &Path, report: &mut Report) -> Result<()> {
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for (served, package, file) in VENDOR {
        let source = match &config.vendor_scripts {
            Some(files) => files
                .iter()
                .find(|path| path.ends_with(Path::new(package).join(file)))
                .cloned(),
            None => Some(node_modules_file(config, package, file)).filter(|path| path.is_file()),
        };
        match source {
            Some(source) => found.push((served, source)),
            None => missing.push(served),
        }
    }
    if !missing.is_empty() {
        let missing = missing.join(", ");
        if config.require_assets {
            return Err(format!(
                "third-party scripts not found ({missing}), but DF_WEB_REQUIRE_ASSETS is set"
            )
            .into());
        }
        report.warnings.push(format!(
            "third-party scripts not found ({missing}): the web UI does not work; run `pnpm install --frozen-lockfile` in crates/df-web or set VENDOR_SCRIPTS"
        ));
        return Ok(());
    }
    for (served, source) in found {
        let target = staged.join(served);
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::copy(source, target)?;
    }
    report.cfgs.push(VENDOR_CFG);
    Ok(())
}

/// Joins the parts of [`HTMX_BUNDLE`] into one staged script, when every part was staged. A part
/// missing (a build without `swc` or without the npm packages) means no bundle; the warnings of
/// the missing kind already say what the UI lacks.
fn stage_htmx_bundle(staged: &Path) -> Result<()> {
    let mut bundle = Vec::new();
    for part in HTMX_BUNDLE_PARTS {
        let path = staged.join(part);
        if !path.is_file() {
            return Ok(());
        }
        if !bundle.is_empty() {
            bundle.extend_from_slice(HTMX_BUNDLE_SEPARATOR.as_bytes());
        }
        bundle.extend_from_slice(&fs::read(path)?);
    }
    let target = staged.join(HTMX_BUNDLE);
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(target, bundle)?;
    Ok(())
}

/// One kind of compiled asset.
struct Kind {
    cfg: &'static str,
    tool: &'static str,
    /// Subject of the warning: what is not embedded.
    missing: &'static str,
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// Runs `command`; `Ok(false)` when the tool is not found.
fn run_tool(command: &mut Command, kind: &Kind, tool: &Tool) -> Result<bool> {
    let error = match command.status() {
        Ok(status) if status.success() => return Ok(true),
        Ok(status) => return Err(format!("{} exited with {status}", kind.tool).into()),
        Err(err) => err,
    };
    if let Some(var) = tool.override_var {
        // The user pointed at this program: it has to run.
        return Err(format!("{var}={} could not be run: {error}", tool.program.display()).into());
    }
    match error.kind() {
        // A `PATH` entry the user cannot read (`/root/...` in a container) makes the search for a
        // program that is not installed fail with "permission denied".
        ErrorKind::NotFound | ErrorKind::PermissionDenied => Ok(false),
        _ => Err(format!("{} could not be run: {error}", kind.tool).into()),
    }
}

/// Returns whether the scripts were staged.
fn stage_scripts(config: &Config, staged: &Path) -> Result<bool> {
    if let Some(built) = &config.web_scripts {
        if built.is_empty() {
            return Err("WEB_SCRIPTS is set but lists no compiled script".into());
        }
        for src in built {
            let name = src
                .file_name()
                .ok_or_else(|| format!("WEB_SCRIPTS entry {} has no file name", src.display()))?;
            fs::copy(src, staged.join(name))?;
        }
        return Ok(true);
    }

    let mut sources = Vec::new();
    for entry in fs::read_dir(config.manifest_dir.join("scripts"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "ts") {
            sources.push(path);
        }
    }
    sources.sort();
    for source in &sources {
        let name = source
            .file_stem()
            .ok_or_else(|| format!("scripts/ entry {} has no file name", source.display()))?;
        let mut command = Command::new(&config.swc.program);
        command
            .current_dir(&config.manifest_dir)
            .arg("compile")
            .arg(source)
            .arg("--config-file")
            .arg(config.manifest_dir.join(".swcrc"))
            .arg("--out-file")
            .arg(staged.join(name).with_extension("js"));
        if !run_tool(&mut command, &SCRIPTS, &config.swc)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Returns whether the stylesheet was staged.
fn stage_styles(config: &Config, staged: &Path) -> Result<bool> {
    let out = staged.join("app.css");
    if let Some(built) = &config.tailwind_app_css {
        fs::copy(built, &out)?;
        return Ok(true);
    }

    let mut command = Command::new(&config.tailwind.program);
    command
        .current_dir(&config.manifest_dir)
        .arg("-i")
        .arg(config.manifest_dir.join("styles/input.css"))
        .arg("-o")
        .arg(&out)
        .arg("--minify");
    run_tool(&mut command, &STYLES, &config.tailwind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const NOT_INSTALLED: &str = "df-web-test-tool-that-is-not-installed";

    struct Fixture {
        dir: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            fs::create_dir_all(root.join("assets")).unwrap();
            fs::write(root.join("assets/logo.svg"), "<svg/>").unwrap();
            fs::create_dir_all(root.join("scripts")).unwrap();
            fs::write(root.join("scripts/tabs.ts"), "").unwrap();
            fs::write(root.join("scripts/notes.md"), "").unwrap();
            fs::create_dir_all(root.join("editor")).unwrap();
            fs::write(root.join(EDITOR_ENTRY), "").unwrap();
            let fixture = Self { dir };
            fixture.install_vendor_packages();
            fixture.install_editor_packages();
            fixture
        }

        /// The `CodeMirror` packages as `pnpm install` leaves them.
        fn install_editor_packages(&self) {
            for package in EDITOR_PACKAGES {
                let path = self
                    .dir
                    .path()
                    .join("node_modules")
                    .join(package)
                    .join("package.json");
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "{}").unwrap();
            }
        }

        /// A stand-in for `esbuild` that writes `bundle of <entry>` to its `--outfile`.
        fn esbuild(&self) -> String {
            let path = self.dir.path().join("esbuild");
            fs::write(
                &path,
                "#!/bin/sh\nfor arg in \"$@\"; do case \"$arg\" in --outfile=*) out=\"${arg#--outfile=}\";; esac; done\necho \"bundle of $1\" > \"$out\"\n",
            )
            .unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path.to_str().unwrap().to_owned()
        }

        /// The packages of `VENDOR` as `pnpm install` leaves them; each file holds its package.
        fn install_vendor_packages(&self) {
            for (_, package, file) in VENDOR {
                let path = self
                    .dir
                    .path()
                    .join("node_modules")
                    .join(package)
                    .join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, format!("{package}/{file}")).unwrap();
            }
        }

        fn staged(&self) -> PathBuf {
            self.dir.path().join("out/assets")
        }

        fn config(&self, swc: &str, tailwind: &str) -> Config {
            Config {
                manifest_dir: self.dir.path().to_owned(),
                require_assets: false,
                web_scripts: None,
                tailwind_app_css: None,
                vendor_scripts: None,
                editor_bundle: None,
                swc: Tool {
                    program: swc.into(),
                    override_var: None,
                },
                tailwind: Tool {
                    program: tailwind.into(),
                    override_var: None,
                },
                esbuild: Tool {
                    program: self.esbuild().into(),
                    override_var: None,
                },
            }
        }
    }

    #[test]
    fn missing_tools_warn_by_name_and_embed_nothing_compiled() {
        let fixture = Fixture::new();
        let report = stage_assets(
            &fixture.config(NOT_INSTALLED, NOT_INSTALLED),
            &fixture.staged(),
        )
        .unwrap();
        assert_eq!(report.cfgs, ["df_web_editor", "df_web_vendor"]);
        assert_eq!(report.warnings.len(), 2);
        assert!(
            report.warnings[0].starts_with("swc not found"),
            "{report:?}"
        );
        assert!(
            report.warnings[1].starts_with("tailwindcss not found"),
            "{report:?}"
        );
        let staged = fixture.staged();
        assert!(staged.join("logo.svg").exists(), "checked-in assets stay");
        assert!(!staged.join("tabs.js").exists() && !staged.join("app.css").exists());
    }

    #[test]
    fn a_missing_tool_is_an_error_when_the_assets_are_required() {
        let fixture = Fixture::new();
        let mut config = fixture.config("true", NOT_INSTALLED);
        config.require_assets = true;
        let err = stage_assets(&config, &fixture.staged()).unwrap_err();
        assert!(err.to_string().contains("tailwindcss"), "{err}");
    }

    #[test]
    fn compiled_kinds_emit_their_cfg() {
        let fixture = Fixture::new();
        let scripts_only =
            stage_assets(&fixture.config("true", NOT_INSTALLED), &fixture.staged()).unwrap();
        assert_eq!(
            scripts_only.cfgs,
            ["df_web_scripts", "df_web_editor", "df_web_vendor"]
        );
        assert_eq!(scripts_only.warnings.len(), 1);
        let both = stage_assets(&fixture.config("true", "true"), &fixture.staged()).unwrap();
        assert_eq!(
            both.cfgs,
            [
                "df_web_scripts",
                "df_web_styles",
                "df_web_editor",
                "df_web_vendor"
            ]
        );
        assert!(both.warnings.is_empty());
    }

    #[test]
    fn output_of_an_earlier_build_does_not_outlive_its_tool() {
        let fixture = Fixture::new();
        let staged = fixture.staged();
        fs::create_dir_all(&staged).unwrap();
        fs::write(staged.join("tabs.js"), "old").unwrap();
        fs::write(staged.join("app.css"), "old").unwrap();
        stage_assets(&fixture.config(NOT_INSTALLED, NOT_INSTALLED), &staged).unwrap();
        assert!(!staged.join("tabs.js").exists() && !staged.join("app.css").exists());
        assert!(staged.join("logo.svg").exists());
    }

    #[test]
    fn bazel_outputs_are_copied_without_running_a_tool() {
        let fixture = Fixture::new();
        let built = fixture.dir.path().join("built");
        fs::create_dir_all(&built).unwrap();
        fs::write(built.join("tabs.js"), "js").unwrap();
        fs::write(built.join("app.css"), "css").unwrap();
        let mut config = fixture.config(NOT_INSTALLED, NOT_INSTALLED);
        config.web_scripts = Some(vec![built.join("tabs.js")]);
        config.tailwind_app_css = Some(built.join("app.css"));
        let report = stage_assets(&config, &fixture.staged()).unwrap();
        assert_eq!(
            report.cfgs,
            [
                "df_web_scripts",
                "df_web_styles",
                "df_web_editor",
                "df_web_vendor"
            ]
        );
        assert_eq!(
            fs::read_to_string(fixture.staged().join("tabs.js")).unwrap(),
            "js"
        );
        assert_eq!(
            fs::read_to_string(fixture.staged().join("app.css")).unwrap(),
            "css"
        );
    }

    #[test]
    fn relative_script_entries_resolve_against_the_manifest_dir_even_with_a_space_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("my crate");
        fs::create_dir_all(manifest.join("bin")).unwrap();
        fs::write(manifest.join("bin/tabs.js"), "js").unwrap();
        let paths = parse_web_scripts("bin/tabs.js bin/other.js", &manifest, None);
        assert_eq!(
            paths,
            [manifest.join("bin/tabs.js"), manifest.join("bin/other.js")]
        );
        let fixture = Fixture::new();
        let mut config = fixture.config(NOT_INSTALLED, "true");
        config.web_scripts = Some(paths[..1].to_vec());
        stage_assets(&config, &fixture.staged()).unwrap();
        assert_eq!(
            fs::read_to_string(fixture.staged().join("tabs.js")).unwrap(),
            "js"
        );
    }

    #[test]
    fn entries_found_relative_to_the_working_directory_win_over_the_manifest_dir() {
        let dir = tempfile::tempdir().unwrap();
        let (exec, manifest) = (dir.path().join("exec root"), dir.path().join("manifest"));
        fs::create_dir_all(exec.join("bin")).unwrap();
        fs::write(exec.join("bin/tabs.js"), "").unwrap();
        let paths = parse_web_scripts("bin/tabs.js", &manifest, Some(&exec));
        assert_eq!(paths, [exec.join("bin/tabs.js")]);
    }

    #[test]
    fn an_empty_bazel_script_list_is_an_error() {
        let fixture = Fixture::new();
        let mut config = fixture.config(NOT_INSTALLED, "true");
        config.web_scripts = Some(Vec::new());
        let err = stage_assets(&config, &fixture.staged()).unwrap_err();
        assert!(err.to_string().starts_with("WEB_SCRIPTS"), "{err}");
    }

    #[test]
    fn a_change_to_a_bazel_output_or_an_override_reruns_the_build() {
        let fixture = Fixture::new();
        let mut config = fixture.config(NOT_INSTALLED, NOT_INSTALLED);
        config.web_scripts = Some(vec!["/built/tabs.js".into()]);
        config.tailwind = Tool {
            program: "/tools/tailwindcss".into(),
            override_var: Some("TAILWIND_BIN"),
        };
        let path_dir = fixture.dir.path().to_str().unwrap().to_owned();
        // The installed packages follow.
        assert_eq!(
            rerun_inputs(&config, Some(path_dir.as_ref()))[..2],
            [PathBuf::from("/built/tabs.js"), "/tools/tailwindcss".into()]
        );
    }

    #[test]
    fn a_tool_looked_up_on_path_reruns_the_build_when_a_readable_path_directory_changes() {
        let fixture = Fixture::new();
        let (bin, other) = (
            fixture.dir.path().join("bin"),
            fixture.dir.path().join("other"),
        );
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&other).unwrap();
        let missing = fixture.dir.path().join("missing");
        let path = env::join_paths([&bin, &missing, &other, &bin]).unwrap();
        let config = fixture.config(NOT_INSTALLED, NOT_INSTALLED);
        assert_eq!(rerun_inputs(&config, Some(&path))[..2], [bin, other]);
    }

    #[test]
    fn a_tool_that_runs_and_fails_is_an_error() {
        let fixture = Fixture::new();
        let err =
            stage_assets(&fixture.config("false", NOT_INSTALLED), &fixture.staged()).unwrap_err();
        assert!(err.to_string().starts_with("swc exited"), "{err}");
    }

    #[test]
    fn an_override_that_cannot_run_is_an_error_naming_the_variable() {
        let fixture = Fixture::new();
        let not_executable = fixture.dir.path().join("swc");
        fs::write(&not_executable, "").unwrap();
        fs::set_permissions(&not_executable, fs::Permissions::from_mode(0o644)).unwrap();
        for program in [not_executable, fixture.dir.path().join("absent")] {
            let mut config = fixture.config(NOT_INSTALLED, NOT_INSTALLED);
            config.swc = Tool {
                program,
                override_var: Some("SWC_BIN"),
            };
            let err = stage_assets(&config, &fixture.staged()).unwrap_err();
            assert!(err.to_string().starts_with("SWC_BIN="), "{err}");
        }
    }

    fn served(staged: &Path, path: &str) -> String {
        fs::read_to_string(staged.join(path)).unwrap_or_default()
    }

    #[test]
    fn the_vendor_table_maps_every_served_path_to_a_package_file_of_package_json() {
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("package.json")).unwrap();
        let dependencies = manifest["dependencies"].as_object().unwrap();
        let served: Vec<&str> = VENDOR.iter().map(|(served, ..)| *served).collect();
        assert_eq!(
            served,
            [
                "vendor/mermaid.min.js",
                "vendor/htmx.min.js",
                "vendor/hx-sse.min.js",
                "vendor/alpine.min.js"
            ]
        );
        for (served, package, file) in VENDOR {
            assert!(dependencies.contains_key(package), "{served}: {package}");
            assert!(file.starts_with("dist/"), "{served}: {file}");
        }
        // The extension ships in the package of htmx, so both move together.
        assert_eq!(VENDOR[1].1, VENDOR[2].1);
    }

    #[test]
    fn installed_packages_are_staged_under_their_served_paths() {
        let fixture = Fixture::new();
        let report = stage_assets(
            &fixture.config(NOT_INSTALLED, NOT_INSTALLED),
            &fixture.staged(),
        )
        .unwrap();
        assert!(report.cfgs.contains(&"df_web_vendor"), "{report:?}");
        for (served_path, package, file) in VENDOR {
            assert_eq!(
                served(&fixture.staged(), served_path),
                format!("{package}/{file}")
            );
        }
    }

    #[test]
    fn the_htmx_bundle_joins_its_parts_in_load_order() {
        let fixture = Fixture::new();
        let built = fixture.dir.path().join("built");
        fs::create_dir_all(&built).unwrap();
        fs::write(built.join("sse-cleanup.js"), "CLEANUP").unwrap();
        let mut config = fixture.config(NOT_INSTALLED, NOT_INSTALLED);
        config.web_scripts = Some(vec![built.join("sse-cleanup.js")]);

        stage_assets(&config, &fixture.staged()).unwrap();

        let mut expected = String::from("htmx.org/dist/htmx.min.js");
        expected.push_str(HTMX_BUNDLE_SEPARATOR);
        expected.push_str("CLEANUP");
        expected.push_str(HTMX_BUNDLE_SEPARATOR);
        expected.push_str("htmx.org/dist/ext/hx-sse.min.js");
        assert_eq!(served(&fixture.staged(), HTMX_BUNDLE), expected);
        // The parts keep their own served paths, byte for byte.
        for (part, content) in [
            ("vendor/htmx.min.js", "htmx.org/dist/htmx.min.js"),
            ("sse-cleanup.js", "CLEANUP"),
            ("vendor/hx-sse.min.js", "htmx.org/dist/ext/hx-sse.min.js"),
        ] {
            assert_eq!(served(&fixture.staged(), part), content, "{part}");
        }
    }

    #[test]
    fn the_htmx_bundle_is_not_staged_when_a_part_is_missing() {
        // The third-party scripts without the compiled scripts.
        let fixture = Fixture::new();
        stage_assets(
            &fixture.config(NOT_INSTALLED, NOT_INSTALLED),
            &fixture.staged(),
        )
        .unwrap();
        assert!(!fixture.staged().join(HTMX_BUNDLE).exists());
        // The compiled scripts without the third-party scripts.
        let fixture = Fixture::new();
        fs::remove_dir_all(fixture.dir.path().join("node_modules")).unwrap();
        let built = fixture.dir.path().join("built");
        fs::create_dir_all(&built).unwrap();
        fs::write(built.join("sse-cleanup.js"), "CLEANUP").unwrap();
        let mut config = fixture.config(NOT_INSTALLED, NOT_INSTALLED);
        config.web_scripts = Some(vec![built.join("sse-cleanup.js")]);
        stage_assets(&config, &fixture.staged()).unwrap();
        assert!(!fixture.staged().join(HTMX_BUNDLE).exists());
    }

    #[test]
    fn vendor_scripts_from_bazel_are_staged_by_their_package_path() {
        let fixture = Fixture::new();
        // Bazel's files sit under a repository tree, not under `node_modules` of the crate.
        let bazel = fixture.dir.path().join("bazel/npm_df_web");
        for (_, package, file) in VENDOR {
            let path = bazel.join(package).join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("bazel {package}/{file}")).unwrap();
        }
        fs::remove_dir_all(fixture.dir.path().join("node_modules")).unwrap();
        let mut config = fixture.config(NOT_INSTALLED, NOT_INSTALLED);
        config.vendor_scripts = Some(
            VENDOR
                .iter()
                .rev()
                .map(|(_, package, file)| bazel.join(package).join(file))
                .collect(),
        );

        let report = stage_assets(&config, &fixture.staged()).unwrap();

        assert!(report.cfgs.contains(&"df_web_vendor"), "{report:?}");
        for (served_path, package, file) in VENDOR {
            assert_eq!(
                served(&fixture.staged(), served_path),
                format!("bazel {package}/{file}")
            );
        }
    }

    #[test]
    fn one_missing_package_file_stages_none_and_warns_with_the_install_command() {
        let fixture = Fixture::new();
        let (_, package, file) = VENDOR[2];
        fs::remove_file(
            fixture
                .dir
                .path()
                .join("node_modules")
                .join(package)
                .join(file),
        )
        .unwrap();

        let report = stage_assets(
            &fixture.config(NOT_INSTALLED, NOT_INSTALLED),
            &fixture.staged(),
        )
        .unwrap();

        assert!(!report.cfgs.contains(&"df_web_vendor"), "{report:?}");
        let warning = report
            .warnings
            .iter()
            .find(|w| w.starts_with("third-party scripts not found"))
            .unwrap_or_else(|| panic!("{report:?}"));
        assert!(warning.contains("vendor/hx-sse.min.js"), "{warning}");
        assert!(!warning.contains("vendor/htmx.min.js"), "{warning}");
        assert!(
            warning.contains("pnpm install --frozen-lockfile"),
            "{warning}"
        );
        assert!(warning.contains("VENDOR_SCRIPTS"), "{warning}");
        for (served_path, ..) in VENDOR {
            assert!(
                !fixture.staged().join(served_path).exists(),
                "{served_path}"
            );
        }
    }

    #[test]
    fn missing_third_party_scripts_are_an_error_when_the_assets_are_required() {
        let fixture = Fixture::new();
        fs::remove_dir_all(fixture.dir.path().join("node_modules")).unwrap();
        fixture.install_editor_packages();
        let mut config = fixture.config("true", "true");
        config.require_assets = true;

        let err = stage_assets(&config, &fixture.staged()).unwrap_err();

        assert!(
            err.to_string().starts_with("third-party scripts not found"),
            "{err}"
        );
        assert!(err.to_string().contains("vendor/mermaid.min.js"), "{err}");
    }

    #[test]
    fn a_vendor_script_list_that_lacks_a_table_row_counts_as_missing() {
        let fixture = Fixture::new();
        let mut config = fixture.config(NOT_INSTALLED, NOT_INSTALLED);
        config.vendor_scripts = Some(vec![fixture.dir.path().join("somewhere/else.js")]);

        let report = stage_assets(&config, &fixture.staged()).unwrap();

        assert!(!report.cfgs.contains(&"df_web_vendor"), "{report:?}");
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("vendor/alpine.min.js"))
        );
    }

    #[test]
    fn installed_package_files_are_rerun_inputs_and_a_missing_install_watches_the_crate() {
        let fixture = Fixture::new();
        let config = fixture.config("true", "true");
        let inputs = rerun_inputs(&config, None);
        for (_, package, file) in VENDOR {
            assert!(
                inputs.contains(
                    &fixture
                        .dir
                        .path()
                        .join("node_modules")
                        .join(package)
                        .join(file)
                ),
                "{package}/{file}"
            );
        }
        fs::remove_dir_all(fixture.dir.path().join("node_modules")).unwrap();
        assert!(rerun_inputs(&config, None).contains(&fixture.dir.path().to_owned()));
    }

    #[test]
    fn the_editor_packages_are_dependencies_of_package_json() {
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("package.json")).unwrap();
        let dependencies = manifest["dependencies"].as_object().unwrap();
        for package in EDITOR_PACKAGES {
            assert!(dependencies.contains_key(package), "{package}");
        }
        // The packages of the Renovate group `CodeMirror` are exactly these.
        let codemirror = dependencies
            .keys()
            .filter(|name| name.starts_with("@codemirror/") || name.starts_with("@lezer/"))
            .count();
        assert_eq!(codemirror, EDITOR_PACKAGES.len());
    }

    #[test]
    fn bazels_editor_bundle_is_staged_as_editor_js_without_running_a_tool() {
        let fixture = Fixture::new();
        let built = fixture.dir.path().join("built.js");
        fs::write(&built, "bazel bundle").unwrap();
        let mut config = fixture.config(NOT_INSTALLED, NOT_INSTALLED);
        config.editor_bundle = Some(built);
        config.esbuild.program = NOT_INSTALLED.into();
        fs::remove_dir_all(fixture.dir.path().join("node_modules/@codemirror")).unwrap();

        let report = stage_assets(&config, &fixture.staged()).unwrap();

        assert!(report.cfgs.contains(&"df_web_editor"), "{report:?}");
        assert_eq!(served(&fixture.staged(), "editor.js"), "bazel bundle");
    }

    #[test]
    fn esbuild_bundles_the_entry_when_the_packages_are_installed() {
        let fixture = Fixture::new();

        let report = stage_assets(
            &fixture.config(NOT_INSTALLED, NOT_INSTALLED),
            &fixture.staged(),
        )
        .unwrap();

        assert!(report.cfgs.contains(&"df_web_editor"), "{report:?}");
        assert_eq!(
            served(&fixture.staged(), "editor.js"),
            format!("bundle of {EDITOR_ENTRY}\n")
        );
    }

    #[test]
    fn a_missing_esbuild_warns_by_name_and_embeds_no_editor() {
        let fixture = Fixture::new();
        let mut config = fixture.config("true", "true");
        config.esbuild.program = NOT_INSTALLED.into();

        let report = stage_assets(&config, &fixture.staged()).unwrap();

        assert!(!report.cfgs.contains(&"df_web_editor"), "{report:?}");
        let warning = report
            .warnings
            .iter()
            .find(|w| w.starts_with("esbuild not found"))
            .unwrap_or_else(|| panic!("{report:?}"));
        assert!(warning.contains("ESBUILD_BIN"), "{warning}");
        assert!(!fixture.staged().join("editor.js").exists());
    }

    #[test]
    fn missing_codemirror_packages_warn_with_their_names_and_the_install_command() {
        let fixture = Fixture::new();
        fs::remove_dir_all(fixture.dir.path().join("node_modules/@codemirror/view")).unwrap();
        fs::remove_dir_all(fixture.dir.path().join("node_modules/@lezer")).unwrap();

        let report = stage_assets(&fixture.config("true", "true"), &fixture.staged()).unwrap();

        assert!(!report.cfgs.contains(&"df_web_editor"), "{report:?}");
        let warning = report
            .warnings
            .iter()
            .find(|w| w.starts_with("CodeMirror packages not found"))
            .unwrap_or_else(|| panic!("{report:?}"));
        assert!(
            warning.contains("@codemirror/view") && warning.contains("@lezer/highlight"),
            "{warning}"
        );
        assert!(!warning.contains("@codemirror/state"), "{warning}");
        assert!(
            warning.contains("pnpm install --frozen-lockfile"),
            "{warning}"
        );
    }

    #[test]
    fn a_missing_editor_is_an_error_when_the_assets_are_required() {
        let fixture = Fixture::new();
        let mut config = fixture.config("true", "true");
        config.require_assets = true;
        config.esbuild.program = NOT_INSTALLED.into();

        let err = stage_assets(&config, &fixture.staged()).unwrap_err();

        assert!(err.to_string().starts_with("esbuild not found"), "{err}");
        assert!(err.to_string().contains("DF_WEB_REQUIRE_ASSETS"), "{err}");
    }

    #[test]
    fn esbuild_that_fails_is_an_error() {
        let fixture = Fixture::new();
        let mut config = fixture.config("true", "true");
        config.esbuild.program = "false".into();

        let err = stage_assets(&config, &fixture.staged()).unwrap_err();

        assert!(err.to_string().starts_with("esbuild exited"), "{err}");
    }

    #[test]
    fn the_entry_and_the_installed_packages_are_rerun_inputs() {
        let fixture = Fixture::new();
        let config = fixture.config("true", "true");

        let inputs = rerun_inputs(&config, None);

        assert!(inputs.contains(&fixture.dir.path().join(EDITOR_ENTRY)));
        for package in EDITOR_PACKAGES {
            assert!(
                inputs.contains(
                    &fixture
                        .dir
                        .path()
                        .join("node_modules")
                        .join(package)
                        .join("package.json")
                ),
                "{package}"
            );
        }
    }

    #[test]
    fn an_override_of_esbuild_is_a_rerun_input_unless_bazel_built_the_bundle() {
        let fixture = Fixture::new();
        let mut config = fixture.config("true", "true");
        config.esbuild = Tool {
            program: "/tools/esbuild".into(),
            override_var: Some("ESBUILD_BIN"),
        };
        assert!(rerun_inputs(&config, None).contains(&PathBuf::from("/tools/esbuild")));

        config.editor_bundle = Some("/built/editor.js".into());
        let inputs = rerun_inputs(&config, None);
        assert!(inputs.contains(&PathBuf::from("/built/editor.js")));
        assert!(!inputs.contains(&PathBuf::from("/tools/esbuild")));
    }
}
