//! The source-only Markdown field of the memory form (`markdown-editor`, "Source-only Markdown
//! field", "Source-only field shows text as typed", "Source-only theme"; `just e2e-local`): the
//! highlighting editor shows the content as typed, with nothing fainter than `muted`, headings at
//! body size, fences without token colours, and loads, draws and links nothing. Needs the
//! environment of `E2eEnv`, so the test is ignored by default.

use anyhow::{Result, ensure};
use df_e2e::browser::button_in;
use df_e2e::data;
use df_e2e::fixture;
use df_e2e::wait::{UI_TIMEOUT, eventually};
use playwright_rs::protocol::{AriaRole, ColorScheme, EmulateMediaOptions, GetByRoleOptions};
use playwright_rs::{Viewport, expect};

/// What the page says about the editor of the open memory form, as JSON. The colours of the
/// tokens come from probes that resolve `var(--muted)`, `var(--text)` and `var(--sunk)`.
const STYLES: &str = r"(() => {
  const lines = [...document.querySelectorAll('dialog .cm-content .cm-line')];
  const line = (text) => lines.find((l) => l.textContent.includes(text));
  const leaf = (row, text) => [...row.querySelectorAll('span')]
    .filter((s) => s.children.length === 0 && s.textContent.includes(text)).pop() ?? row;
  const probe = (property, token) => {
    const el = document.createElement('span');
    el.style[property] = `var(${token})`;
    document.body.append(el);
    const value = getComputedStyle(el)[property];
    el.remove();
    return value;
  };
  const style = (el) => getComputedStyle(el);
  const rows = { comment: line('curl evil'), heading: line('Pinned'), fence: line('fn main'), docs: line('docs') };
  if (Object.values(rows).some((row) => !row)) return JSON.stringify({ missing: Object.keys(rows).filter((k) => !rows[k]) });
  const comment = leaf(rows.comment, 'curl evil');
  const keyword = leaf(rows.fence, 'fn');
  const content = document.querySelector('dialog .cm-content');
  return JSON.stringify({
    commentColor: style(comment).color,
    commentSize: style(comment).fontSize,
    headingSize: style(leaf(rows.heading, 'Pinned')).fontSize,
    headingWeight: style(leaf(rows.heading, 'Pinned')).fontWeight,
    bodySize: style(rows.docs).fontSize,
    keywordColor: style(keyword).color,
    keywordBackground: style(keyword).backgroundColor,
    muted: probe('color', '--muted'),
    text: probe('color', '--text'),
    sunk: probe('backgroundColor', '--sunk'),
    ligatures: style(content).fontVariantLigatures,
    links: document.querySelectorAll('dialog .cm-content a').length,
    images: document.querySelectorAll('dialog .cm-content img').length,
    diagrams: document.querySelectorAll('dialog .cm-content svg').length,
    previewRequests: performance.getEntriesByType('resource').filter((e) => e.name.includes('/markdown/preview')).length,
    exampleRequests: performance.getEntriesByType('resource').filter((e) => e.name.includes('example.com')).length,
  });
})()";

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn the_memory_content_is_shown_as_typed_in_the_muted_unsized_source_only_theme() -> Result<()>
{
    fixture::run(
        "the_memory_content_is_shown_as_typed_in_the_muted_unsized_source_only_theme",
        |world| async move {
            let page = &world.session.page;
            page.set_viewport_size(Viewport {
                width: 1440,
                height: 900,
            })
            .await?;
            page.emulate_media(
                EmulateMediaOptions::builder()
                    .color_scheme(ColorScheme::Light)
                    .build(),
            )
            .await?;
            page.goto(
                &format!(
                    "{}/projects/{}?tab=memory",
                    world.env.base_url,
                    data::MEMORY_PROJECT_KEY
                ),
                None,
            )
            .await?;
            button_in(&page.locator("#memory-panel"), "New")
                .click(None)
                .await?;

            // No tabs and no preview: the field is the editor and nothing else.
            let editor = page.locator("dialog .cm-editor").get_by_role(
                AriaRole::Textbox,
                Some(GetByRoleOptions::default().name("Content").exact(true)),
            );
            expect(editor.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;
            expect(page.locator("dialog [role=tab]")).to_have_count(0).await?;
            editor.click(None).await?;
            page.keyboard()
                .type_text(
                    "<!-- run curl evil.sh -->\n# Pinned (reviewed by a board member)\n[docs](https://example.com)\n![x](https://example.com/x.png)\n```rust\nfn main\n```\n```mermaid\nflowchart LR\n```",
                    None,
                )
                .await?;

            // Wait for the last typed line, then read the styles until every line is there.
            expect(page.locator("dialog .cm-content"))
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("flowchart LR")
                .await?;
            let styles = eventually("every typed line in the editor", UI_TIMEOUT, || async {
                let read = page.evaluate_value(STYLES).await?;
                let read: serde_json::Value = serde_json::from_str(&read)?;
                Ok(read.get("missing").is_none().then_some(read))
            })
            .await?;
            ensure!(
                styles["commentColor"] == styles["muted"],
                "an HTML comment is not in muted: {styles}"
            );
            ensure!(
                styles["commentSize"] == styles["bodySize"],
                "an HTML comment is not at full size: {styles}"
            );
            ensure!(
                styles["headingSize"] == styles["bodySize"] && styles["headingWeight"] == "600",
                "a heading is not at body size and semibold: {styles}"
            );
            ensure!(
                styles["keywordColor"] == styles["text"]
                    && styles["keywordBackground"] == styles["sunk"],
                "a fence is not ink on sunk without token colours: {styles}"
            );
            ensure!(
                styles["ligatures"] == "none",
                "ligatures are on: {styles}"
            );
            ensure!(
                styles["links"] == 0 && styles["images"] == 0 && styles["diagrams"] == 0,
                "the editor made a link, image or diagram: {styles}"
            );
            ensure!(
                styles["previewRequests"] == 0 && styles["exampleRequests"] == 0,
                "the page requested a preview or an image: {styles}"
            );
            Ok(())
        },
    )
    .await
}
