# Design boards: project-image-builds

- Status: approved (2026-12-14)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Project image / Projects · settings page, image build | `/projects/<key>` | project `DF` with source "Build from repository"; builds #3 `running`, #2 `failed`, #1 `succeeded`, started by Jane Doe | 1440 |
| Config - Project image / Projects · image source states | `/projects/<key>` | Image with empty reference saved; Instance default (`sandbox.defaultImage` `ghcr.io/example/base:1`); `imageBuild.pushSecret` unset; "Build from repository" chosen before the first save. Partial board: Sandbox group only | 1440 |
| Config - Project image / Projects · settings page, no project image | `/projects/<key>` | `DF` on "Instance default", no `sandbox.defaultImage`. Partial board: header, notice and Sandbox group | 1440 |
| Config - Project image / Phone · project settings, image build | `/projects/<key>` | as Projects · settings page, image build; scrolled to Sandbox | 390 |
| Config - Image build page / Build page · running, live log | `/projects/<key>/builds/<n>` | build #3 of `DF` `running`, builder output with step lines and HTML in a line | 1440 |
| Config - Image build page / Build page · failed, succeeded with dropped log | `/projects/<key>/builds/<n>` | build #2 `failed` before its pod (missing Containerfile at `9e3d1aa`); build #1 `succeeded` with digest, 15 MiB of output. Partial board: main column only | 1440 |
| Config - Image build page / Task details · waiting for image build | `/tasks/<key>` | task DF-23 `queued`, `DF` builds its image, latest build #2 `failed`. Partial board: details only | 1440 |
| Config - Image build page / Phone · build page | `/projects/<key>/builds/<n>` | as Build page · running, live log | 390 |

## Decisions the specs don't carry

- Push policy page (added 2026-12-14 with the `push-checks` delta, no board): `.dark-factory/**` shows as the first row of the default protected globs like any other glob, and the "Always rejected" notice drops ".dark-factory/**". Text-only change on an existing page.
- Image source and builds live in the existing group "Sandbox" of the General tab, between the group heading and "Adapter command (optional)"; no new tab. Radio rows use the `Question option` pattern (`question::input`): 20 px control, label in `text`, description in `muted`.
- The image reference field sits under the "Image" row, indented to the label (30 px), and is rendered only while "Image" is chosen.
- "Build image" and "Cancel build" are secondary buttons (Lucide `hammer`, `x`), outside the project form: they post on their own and don't save the form. "Save project" stays the only form submit.
- Saving the form today swaps only the heading and the "Project saved" status. When the save changes the image source, the response also swaps the Sandbox group, so the build list (with build 1 after switching to "Build from repository") and the image reference field match the stored source without a reload.
- Build rows (desktop): one 52 px line, `#<n>` (mono, 500), state badge, meta in `muted`, then "Cancel build" (queued or running only) and a `chevron-right` in `faint`; the whole row links to the build page. Rows sit in a bordered list (`border`, 10 px radius) with dividers. Phone: two lines (`#<n>` + badge + chevron, then meta) and a full-width 44 px "Cancel build" under the meta.
- Build state badges reuse `Tone`: queued and preparing → queued ("Queued", "Preparing"), running → running, succeeded → completed ("Succeeded"), failed → failed, cancelled → cancelled. "Live" uses the completed tone, like the egress traffic badge.
- The "No project image" notice uses `danger-soft` with a Lucide `circle-alert` in `failed`, title 13 px semibold, body `muted`; it sits between the page header and the tabs. The "Not configured: …" description is in `failed`.
- Build page: details are a two-column list (label 120 px in `muted`, value in `text`; Commit, Context hash, Image and Digest in mono) above a divider and the "Log" section; the failure notice ("Failed: <reason>") is the first item of the details. Phone stacks label above value in a card.
- Log box: `sunk` background, 8 px radius, 12 px mono, gutter of 32 px right-aligned line numbers in `faint`, 12 px gap; container lines are 500 weight in `muted` without a number; step lines 600 weight; the "Earlier output dropped" line is italic `muted` Inter. Matching runs on the server per line; no syntect (the Markdown highlighter has no console syntax and stops at 64 KiB).
- Task waiting reason: in the "Now" section of the task details, a second line under the status with Lucide `hourglass` (14 px, `muted`), text in `muted`, "Build #<n>" underlined like the other detail links.
