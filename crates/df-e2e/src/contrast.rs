//! What the contrast check does with the answer of axe-core's `color-contrast` rule
//! (`tests/contrast.rs`, `browser::contrast_violations`).
//!
//! axe sorts a measured failure into `incomplete` instead of `violations` when the text is
//! 1:1 on its background (`messageKey` `equalRatio`) or a single character below its threshold
//! (`shortTextContent`, which might be an icon). Rather than list such keys, [`judge`] reads the
//! measurement itself, whichever list a node is in: a node with both colours and a ratio fails when
//! the ratio is below the expected one. A node axe could not measure (text on an image or a
//! gradient, overlapped by another element) goes to the diagnostics with its `messageKey`. The data
//! sits in `nodes[].any[].data` (axe-core 4.14, `color-contrast-evaluate.js`).

use serde_json::Value;

/// A text that is below its minimum contrast.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub selector: String,
    pub ratio: f64,
    /// 4.5 for normal text, 3 for large text.
    pub expected: f64,
    pub foreground: String,
    pub background: String,
}

impl Finding {
    /// One line for the failure of a test: where, which element and what was measured.
    pub fn describe(&self, page: &str, theme: &str) -> String {
        format!(
            "{page} ({theme}): `{}` is {}:1, the minimum is {}:1 ({} on {})",
            self.selector, self.ratio, self.expected, self.foreground, self.background
        )
    }
}

/// The failures of a page and the nodes axe could not judge.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub failures: Vec<Finding>,
    /// Nodes without a measurement, with the reason axe gave.
    pub diagnostics: Vec<String>,
}

/// Reads `{ violations, incomplete }` as `contrast_violations` pruned them from axe's result.
pub fn judge(results: &Value) -> Report {
    let mut report = Report::default();
    for (list, reported) in [("violations", true), ("incomplete", false)] {
        for rule in results[list].as_array().into_iter().flatten() {
            for node in rule["nodes"].as_array().into_iter().flatten() {
                judge_node(node, reported, &mut report);
            }
        }
    }
    report
}

fn judge_node(node: &Value, reported: bool, report: &mut Report) {
    let selector = selector_of(&node["target"]);
    let data = node["any"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|check| &check["data"])
        .find(|data| data.is_object())
        .unwrap_or(&Value::Null);
    let (Some(foreground), Some(background), Some(ratio)) = (
        data["fgColor"].as_str(),
        data["bgColor"].as_str(),
        data["contrastRatio"].as_f64().filter(|ratio| *ratio > 0.0),
    ) else {
        if reported {
            // axe itself called it a violation: keep it, with what is known.
            report.failures.push(Finding {
                selector,
                ratio: 0.0,
                expected: expected_ratio(data),
                foreground: data["fgColor"].as_str().unwrap_or("?").to_owned(),
                background: data["bgColor"].as_str().unwrap_or("?").to_owned(),
            });
        } else {
            let key = data["messageKey"].as_str().unwrap_or("no measurement");
            report
                .diagnostics
                .push(format!("`{selector}` not measured ({key})"));
        }
        return;
    };
    let expected = expected_ratio(data);
    if reported || ratio < expected {
        report.failures.push(Finding {
            selector,
            ratio,
            expected,
            foreground: foreground.to_owned(),
            background: background.to_owned(),
        });
    }
}

/// `expectedContrastRatio` is a string such as `4.5:1`.
fn expected_ratio(data: &Value) -> f64 {
    let expected = &data["expectedContrastRatio"];
    expected
        .as_f64()
        .or_else(|| {
            expected
                .as_str()
                .and_then(|text| text.trim_end_matches(":1").parse().ok())
        })
        .unwrap_or(4.5)
}

/// The selectors of the path to the node (a shadow root or a frame adds one array level).
fn selector_of(target: &Value) -> String {
    match target {
        Value::String(selector) => selector.clone(),
        Value::Array(parts) => parts
            .iter()
            .map(selector_of)
            .collect::<Vec<_>>()
            .join(" >> "),
        _ => "(unknown element)".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn node(target: &str, data: &Value) -> Value {
        json!({ "target": [target], "any": [{ "data": data }] })
    }

    fn incomplete(node: Value) -> Value {
        json!({ "violations": [], "incomplete": [{ "nodes": [node] }] })
    }

    #[test]
    fn a_violation_fails_with_its_measurement() {
        let results = json!({
            "violations": [{ "nodes": [node("p.note", &json!({
                "fgColor": "#a8a29e", "bgColor": "#ffffff", "contrastRatio": 2.4,
                "expectedContrastRatio": "4.5:1", "messageKey": null,
            }))] }],
            "incomplete": [],
        });

        let report = judge(&results);

        assert_eq!(
            report.failures,
            [Finding {
                selector: "p.note".into(),
                ratio: 2.4,
                expected: 4.5,
                foreground: "#a8a29e".into(),
                background: "#ffffff".into(),
            }]
        );
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn text_that_equals_its_background_fails_though_axe_reports_it_as_incomplete() {
        let results = incomplete(node(
            "a.avatar-link",
            &json!({
                "fgColor": "#ffffff", "bgColor": "#ffffff", "contrastRatio": 1,
                "expectedContrastRatio": "4.5:1", "messageKey": "equalRatio",
            }),
        ));

        let report = judge(&results);

        assert_eq!(report.failures.len(), 1, "{report:?}");
        assert_eq!(report.failures[0].ratio, 1.0);
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn short_text_below_its_minimum_fails_and_at_or_above_it_passes() {
        let short = |ratio: f64, expected: &str| {
            incomplete(node(
                "span.icon",
                &json!({
                    "fgColor": "#767676", "bgColor": "#ffffff", "contrastRatio": ratio,
                    "expectedContrastRatio": expected, "messageKey": "shortTextContent",
                }),
            ))
        };

        let below = judge(&short(2.9, "3:1"));
        let at = judge(&short(3.0, "3:1"));
        let above = judge(&short(4.6, "4.5:1"));

        assert_eq!(below.failures.len(), 1, "{below:?}");
        assert_eq!(below.failures[0].expected, 3.0);
        assert!(
            at.failures.is_empty() && at.diagnostics.is_empty(),
            "{at:?}"
        );
        assert!(
            above.failures.is_empty() && above.diagnostics.is_empty(),
            "{above:?}"
        );
    }

    #[test]
    fn large_text_between_three_and_four_and_a_half_to_one_is_not_reported() {
        // axe expects 3:1 of large text and measures 4:1 (a node of `incomplete`): it passes. A node
        // of `violations` always fails, so only `incomplete` needs this case.
        let large = json!({
            "fgColor": "#767676", "bgColor": "#e7e5e4", "contrastRatio": 4.0,
            "expectedContrastRatio": "3:1", "messageKey": "shortTextContent",
        });

        let report = judge(&incomplete(node("h1.title", &large)));

        assert!(report.failures.is_empty(), "{report:?}");
        assert!(report.diagnostics.is_empty(), "{report:?}");
    }

    #[test]
    fn text_without_a_measurement_goes_to_the_diagnostics_with_its_reason() {
        let unmeasured = judge(&incomplete(node(
            "b.x",
            &json!({ "messageKey": "shortTextContent", "expectedContrastRatio": "4.5:1" }),
        )));
        let image = judge(&incomplete(node(
            "section.hero",
            &json!({ "messageKey": "bgImage", "fgColor": "#111111" }),
        )));

        assert!(unmeasured.failures.is_empty() && image.failures.is_empty());
        assert_eq!(
            unmeasured.diagnostics,
            ["`b.x` not measured (shortTextContent)"]
        );
        assert_eq!(image.diagnostics, ["`section.hero` not measured (bgImage)"]);
    }

    #[test]
    fn a_failure_names_the_page_the_theme_the_element_the_ratio_and_the_colours() {
        let finding = Finding {
            selector: "main > a.avatar-link".into(),
            ratio: 1.0,
            expected: 4.5,
            foreground: "#00ff41".into(),
            background: "#ffffff".into(),
        };

        assert_eq!(
            finding.describe("/requests", "dark"),
            "/requests (dark): `main > a.avatar-link` is 1:1, the minimum is 4.5:1 (#00ff41 on #ffffff)"
        );
    }

    #[test]
    fn a_target_through_a_shadow_root_or_frame_is_joined() {
        let results = incomplete(json!({
            "target": [["#host", "span.inner"]],
            "any": [{ "data": { "fgColor": "#000000", "bgColor": "#000000", "contrastRatio": 1 } }],
        }));

        assert_eq!(judge(&results).failures[0].selector, "#host >> span.inner");
    }
}
