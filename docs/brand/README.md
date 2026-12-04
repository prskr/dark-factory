# Brand files

The Dark Factory mark is a saw-tooth roof over six sandboxes, four of them lit. Its source is
`crates/df-web/src/components/icons/logo.svg` (32-unit grid). The web UI shows it in the
navigation rail on a dark tile with an accent ring (`components::logo`), and as favicon on the
tile without the ring (`crates/df-web/assets/logo.svg`, also the docs site's logo and favicon).

| File | Use |
| --- | --- |
| `avatar.svg` | Source of the avatar: the mark at 80 % on a full-bleed dark square, so it survives a round crop |
| `avatar.png`, `avatar.webp` | 512 × 512 px, for the bot account of a forge (GitHub App logo, Forgejo user avatar) |

Colours: tile `#0c0a09`, roof `#e7e5e4`, lit sandbox `#00ff41` (the UI's accent), dark sandbox
`#44403c`.

After a change of `avatar.svg`, render it at 512 × 512 px with an SVG renderer and save it as PNG
and as lossless WebP. The checked-in files were rendered with Chromium.
