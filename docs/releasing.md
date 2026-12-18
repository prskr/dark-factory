# Releasing

A release is one manually started GitHub Actions workflow. It computes the version, pushes all images and the Helm chart, and only then creates the Git tag and the GitHub Release.

## Cut a release

1. Make sure `main` contains what should be released and CI is green.
2. In GitHub: Actions, workflow **Release**, **Run workflow**, branch `main` (no inputs). With the GitHub CLI: `gh workflow run release.yaml --ref main`.
3. Follow the run (`gh run watch`). When it succeeds, release `v<version>` exists with the notes rendered from the commits (see "Release notes").

A failed run leaves no tag and no GitHub Release; start it again and it computes the same version. Images and the chart pushed by the failed run stay in GHCR and are overwritten by the next run.

Pushing a tag does not start a release.

## Version

Format `YYYY.M.N`: year and month (UTC, no leading zero) of the release date, and `N`, the number of the release in that month starting at `0` (`2026.11.0`, `2026.11.1`, `2026.12.0`). The tag is `v<version>`; images and the chart use `<version>` without `v`. The version is valid SemVer without pre-release suffix.

`cargo xtask next-version` prints the next one. A version counts as used when a tag `v<version>` or a GitHub Release `v<version>` (draft or published) exists, so deleting only the tag does not free it. `N` is one more than the highest used `N` of the month (numeric comparison). Names that do not parse, and versions of other months, are ignored. Run it locally to preview the version: it needs `git` with the tags fetched and an authenticated `gh`.

## Workflow

```mermaid
flowchart LR
  A[version: guard main, cargo xtask next-version] --> B[images: bazel run //deploy:push_images]
  A --> C[reference-images: claude-project, claude-harness, opencode-harness, harness digests]
  B --> D[chart: pin image digests, helm package, helm push]
  C --> D
  D --> E[publish: gh release create]
  E --> F[docs: publish.sh release]
```

| Job | What it does |
|---|---|
| `version` | Fails unless the run is on `main`. Outputs the version and the commit SHA that all later jobs check out. |
| `images` | Verifies the images and pushes control plane, runtime, the plugins and test project with `--//build:version=<version>`; outputs the digest of each (computed by the build with the same flags). |
| `reference-images` | Pushes `claude-project:<version>`, `claude-harness:<adapter version>` and `opencode-harness:<OpenCode version>`; outputs their digests and the harness tags. The chart pins the harness digests. |
| `chart` | Runs after both image jobs, so a published chart never references a missing image. Copies the chart, writes the digests of the six default chart images into the values (`image.controlPlane.digest`, `image.runtime.digest`, `image.harness.claudeCode.digest`, `image.harness.opencode.digest`, `plugins.forgejo.image.digest`, `plugins.github.image.digest`), packages it with `--version` and `--app-version` set to the release version and pushes it to `oci://ghcr.io/prskr/dark-factory/charts/dark-factory`. Optional images the operator enables later (e.g. the OpenBao secret-store plugin) are not pinned; the operator supplies their digest. |
| `publish` | Checks out the built commit with all tags, renders the notes with `git-cliff` (`cliff.toml`) and creates tag `v<version>` on that commit and the GitHub Release with `--notes-file`. Only job with `contents: write`. |
| `docs` | Runs after `publish`, so no docs exist for a version without a tag. Builds the docs from the released commit and publishes `/docs/<version>/`, `/docs/latest/` and `/versions.json` to `gh-pages` (see "Docs site"). Re-run this job alone when it fails. |

Two releases never run at the same time (`concurrency: release`).

The Bazel steps of `images` and `reference-images` build and test with `--config=rbe` (BuildBuddy remote execution, [ADR-0058](adr/0058-hermetic-c-toolchain.md)); the push tools (`bazel run`) run on the runner and download the image layers first. If BuildBuddy is unavailable, replace `--config=rbe` with `--config=cache` in `BAZEL_ARGS` of both jobs (and of `ci.yaml`). The first release after the switch is the end-to-end check of the push step under `--config=rbe`: watch it.

The binaries report the version as `df_telemetry::VERSION`: Bazel passes `--//build:version`, plain `cargo` builds report `dev` unless `DF_VERSION` is set at build time. It is shown in the profile menu of the web UI and exported as OTel `service.version`.

## Release notes

The notes are rendered by `git-cliff` from the commits between the previous release tag and the released commit; the commit format is in [commits.md](commits.md). They hold, in this order:

1. The `helm install` command and a table of the chart and every pushed image as `<repository>:<tag>@<digest>` (the `images` and `reference-images` jobs pass the digests to `cliff.toml` as `RELEASE_DIGEST_*` and `RELEASE_TAG_*` environment variables).
2. **Breaking changes**: every `Breaking:` trailer with its commit's subject.
3. **Features**, **Fixes**, **Security**, **Performance**, **Documentation** by `Type:` trailer, and a collapsed **Dependencies** section. Commits of type `refactor`, `test`, `build`, `ci` and `chore` are not listed.

Commits in the old form `type(scope): summary` are listed as `scope: summary` with their type, unscoped ones (`feat: summary`) as `summary` (`docs:`, `ci:`, `build:` and `deps:` without parentheses read as scopes of the new format and are not listed), a `!` after the type as a breaking change, and `BREAKING CHANGE:`, `BREAKING-CHANGE:` and `BREAKING:` footers, with their continuation lines, as breaking changes. These preprocessors in `cliff.toml` are marked `TRANSITION` and are deleted after the first release in the new format.

Preview the notes of the commits since the latest release tag, with placeholders instead of digests: `just release-notes` (or `git cliff --unreleased --tag vPREVIEW --strip all` with the pinned tools on `PATH`).

## Docs site

The site `https://www.dark-factory.eu/` is built with Hugo (theme Hextra, vendored in `docs/_vendor`) from `docs/` and served by GitHub Pages from the `gh-pages` branch. `docs/push.sh` (fetch, `docs/publish.sh`, commit, push) updates that branch; the workflows `docs.yaml` (push to `main`) and `release.yaml` (job `docs`) call it. They run in separate concurrency groups with a push retry (below).

| Path | Owner | Written by |
|---|---|---|
| `/` (landing page), `/404.html`, `/CNAME`, `/.nojekyll`, `/docs/index.html` | `main` | `publish.sh <dir> main` |
| `/docs/dev/` | `main` | `publish.sh <dir> main` |
| `/docs/<version>/` | release | `publish.sh <dir> release <version>` |
| `/docs/latest/`, `/versions.json` | release | `publish.sh <dir> release <version>` |

`/docs/` forwards to `latest/`, or to `dev/` while no release exists. A release older than the newest one in `versions.json` is refused without changing anything, so re-running an old workflow cannot move `latest` back. The version switcher and the outdated banner read `/versions.json` in the browser, so old docs list newer releases.

`versions.json` lists `dev` first and then the releases, newest first; it is written by the first release, and the switcher falls back to `dev` before that. `docs.yaml` (push to `main`) and the release `docs` job run in separate concurrency groups (`gh-pages-main`, `gh-pages-release`): GitHub cancels a pending run when a newer one queues in the same group, so a shared group could drop the docs of a release. A superseded pending `main` publish is harmless. Because both can push at the same time, `docs/push.sh` retries a rejected push up to three times (`MAX_ATTEMPTS`): it fetches `gh-pages` again, resets to it and runs `publish.sh` again, so neither overwrites the other's paths. If all three attempts fail, re-run the failed job.

Local work (Hugo comes from `build/with_tools.sh`, no Go needed):

```bash
just docs-serve                   # live reload on http://localhost:1313
just docs-build                   # the site as publish.sh main writes it, into target/docs-site
docs/publish_test.sh              # tests of publish.sh (stub hugo, temporary directories)
docs/push_test.sh                 # tests of push.sh (local bare repository as remote)
docs/links_test.sh                # tests of the link check
just docs-theme-update v0.13.0    # new Hextra release (needs Go); check light and dark afterwards
```

Screenshots on the landing page (`docs/landing/images/`, Git LFS; the docs workflows check out with `lfs: true`) come from the running app, not from the design file. To retake one:

1. `just serve-local`, then `just seed-demo` (the demo profile: 3 projects, 3 personas and 14 tasks in every state with transcripts, usage and artifacts, see `docs/demo.md`, "Demo profile"); log in as `admin@example.com` / `password`. `just seed` writes only the technical e2e fixtures and leaves the task list empty.
2. Playwright at 1440 x 900, light theme, open the view (for example `/tasks/WEB-5` with its Artifacts tab, `/tasks/PAY-2` with a pending question, or `/egress/log`, whose traffic comes from `--demo-flows`).
3. Save the viewport as WebP (`browser_take_screenshot` with `type: webp`; with the Playwright container, copy it out with `podman cp`) under the same name in `docs/landing/images/`.

Links between published pages are relative (root-relative page links are checked too) and checked by the build: a broken link or an absolute `https://www.dark-factory.eu/...` link fails it. Link to unpublished repository files with a `https://github.com/prskr/dark-factory/blob/main/...` URL. The configuration references are mounted from the crates (`docs/config/_default/module.yaml`), not copied.

## Install a release

```bash
helm install df oci://ghcr.io/prskr/dark-factory/charts/dark-factory --version 2026.11.0
helm template df oci://ghcr.io/prskr/dark-factory/charts/dark-factory --version 2026.11.0 | grep 'image:'
```

The six default chart images (control plane, runtime, both harnesses, forgejo and github plugins) are pinned by the digest the release pushed. For the control plane, runtime and plugin images the chart `appVersion` tag is the fallback when no digest is set; the harness images fall back to their configured tag (the adapter or OpenCode version) and the render fails when both digest and tag are empty. Optional images the operator enables later (e.g. the OpenBao secret-store plugin) are not pinned by the release.

## One-time setup

Before the first release is announced:

1. **DNS for `www.dark-factory.eu`** (docs site, change `docs-site`): `A`/`AAAA` records of the apex domain to GitHub Pages and a `www` `CNAME` to `prskr.github.io`.
2. **GitHub Pages**: Settings, Pages, source "Deploy from a branch" `gh-pages`, enable "Enforce HTTPS".
3. **Package visibility**: new GHCR packages are private. After the first release make the `charts/dark-factory` package and every new image package public (GitHub, Packages, package settings, Change visibility). Until then the release installs only with GHCR credentials.
4. **Stale tags**: delete the old `latest` tags of `claude-harness` and `claude-project` (package settings, Versions). Releases no longer move them.
