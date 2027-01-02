//! Parsed HTML for tests: find an element by what identifies it — its `id`, a `data-*` or
//! `aria-*` attribute, or its role with its accessible name — instead of by a class or by raw
//! markup text. A response is parsed once ([`Document::parse`]) and searched any number of times.
//!
//! The accessible name is simplified, not the full accname spec: `aria-label` wins, then the
//! text content with whitespace collapsed; a `field` is named by its `<label>` (through `for`
//! or by wrapping the field). Left out: `aria-labelledby`, image `alt` text, names from the
//! contents of a button, and every other step of the algorithm.
//!
//! A failed search panics with what was searched and the candidates found instead, so a wrong
//! expectation names the elements the page actually has.

use scraper::{ElementRef, Html, Selector};

/// A parsed response.
pub(crate) struct Document {
    html: Html,
}

/// An element found in a [`Document`].
#[derive(Clone, Copy)]
pub(crate) struct Element<'a> {
    element: ElementRef<'a>,
}

impl Document {
    /// Parses `source`.
    pub(crate) fn parse(source: &str) -> Self {
        Self {
            html: Html::parse_document(source),
        }
    }

    /// The one element with this `id`; panics with the ids found when there is none or several.
    pub(crate) fn by_id(&self, id: &str) -> Element<'_> {
        let found = self.select(&format!(r#"[id="{id}"]"#));
        let candidates = self
            .select("[id]")
            .iter()
            .map(|element| element.attr("id").unwrap_or(""))
            .collect::<Vec<_>>()
            .join(", ");
        one(
            found,
            &format!("element with id {id:?}"),
            &format!("ids: {candidates}"),
        )
    }

    /// The one element whose attribute `name` (a `data-*` or `aria-*` attribute) equals `value`.
    pub(crate) fn by_attr(&self, name: &str, value: &str) -> Element<'_> {
        let found = self.select(&format!(r#"[{name}="{value}"]"#));
        let candidates = self
            .select(&format!("[{name}]"))
            .iter()
            .map(|element| element.attr(name).unwrap_or(""))
            .collect::<Vec<_>>()
            .join(", ");
        one(
            found,
            &format!("element with {name}={value:?}"),
            &format!("{name} values: {candidates}"),
        )
    }

    /// Every element carrying the attribute `name`, whatever its value.
    pub(crate) fn all_with_attr(&self, name: &str) -> Vec<Element<'_>> {
        self.select(&format!("[{name}]"))
    }

    /// The one element with this role and accessible name. Roles: `button`, `link`, `heading`
    /// and `field` (a field is named by its label).
    pub(crate) fn by_role(&self, role: &str, name: &str) -> Element<'_> {
        let all = self.all_by_role(role);
        let found = all
            .iter()
            .filter(|element| accessible_name(&self.html, &element.element, role) == name)
            .copied()
            .collect();
        let candidates = all
            .iter()
            .map(|element| {
                format!(
                    "{} {:?}",
                    element.tag(),
                    accessible_name(&self.html, &element.element, role)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        one(
            found,
            &format!("{role} with accessible name {name:?}"),
            &format!("{role} candidates: {candidates}"),
        )
    }

    /// Every element with this role, for counts and for "the page offers no such action".
    pub(crate) fn all_by_role(&self, role: &str) -> Vec<Element<'_>> {
        self.select(role_selector(role))
    }

    fn select(&self, selector: &str) -> Vec<Element<'_>> {
        let selector = Selector::parse(selector)
            .unwrap_or_else(|error| panic!("invalid selector {selector:?}: {error:?}"));
        self.html
            .select(&selector)
            .map(|element| Element { element })
            .collect()
    }
}

impl<'a> Element<'a> {
    /// The tag name (`details`, `button`, …).
    pub(crate) fn tag(&self) -> &str {
        self.element.value().name()
    }

    /// The value of the attribute `name`, when present.
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.element.value().attr(name)
    }

    /// The text content, whitespace collapsed to single spaces.
    pub(crate) fn text(&self) -> String {
        collapse(&self.element.text().collect::<Vec<_>>().join(" "))
    }

    /// Whether this element sits inside `ancestor` (at any depth).
    pub(crate) fn is_inside(&self, ancestor: &Element<'a>) -> bool {
        self.element
            .ancestors()
            .any(|node| node.id() == ancestor.element.id())
    }
}

/// The one element of `found`, or a panic that names the search and the candidates.
fn one<'a>(found: Vec<Element<'a>>, what: &str, candidates: &str) -> Element<'a> {
    let mut found = found.into_iter();
    match (found.next(), found.next()) {
        (Some(element), None) => element,
        (None, _) => panic!("no {what}; found {candidates}"),
        (Some(_), Some(_)) => panic!("several elements match {what}; found {candidates}"),
    }
}

/// The simplified accessible name of `element` for `role` (see the module docs).
fn accessible_name(html: &Html, element: &ElementRef<'_>, role: &str) -> String {
    if let Some(label) = element.value().attr("aria-label") {
        return collapse(label);
    }
    if role == "field" {
        if let Some(id) = element.value().attr("id") {
            let selector =
                Selector::parse(&format!(r#"label[for="{id}"]"#)).expect("label selector");
            if let Some(label) = html.select(&selector).next() {
                return collapse(&label.text().collect::<Vec<_>>().join(" "));
            }
        }
        if let Some(name) = element.ancestors().find_map(|node| {
            let ancestor = ElementRef::wrap(node)?;
            (ancestor.value().name() == "label")
                .then(|| collapse(&ancestor.text().collect::<Vec<_>>().join(" ")))
        }) {
            return name;
        }
    }
    collapse(&element.text().collect::<Vec<_>>().join(" "))
}

/// The selector of a role; panics on an unsupported role name.
fn role_selector(role: &str) -> &'static str {
    match role {
        "button" => r#"button, [role="button"]"#,
        "link" => r#"a[href], [role="link"]"#,
        "heading" => r#"h1, h2, h3, h4, h5, h6, [role="heading"]"#,
        "field" => "input, select, textarea",
        other => panic!("unsupported role {other:?}; supported: button, link, heading, field"),
    }
}

/// Collapses every run of whitespace to one space and trims the ends.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"
        <details id="task-sidecars">
            <summary>Sidecars <span data-count="1">1</span></summary>
            <ul>
                <li>
                    <p>postgres</p>
                    <p>running · 2 restarts</p>
                    <button type="button" aria-label="Log of sidecar postgres"
                        hx-get="/tasks/DF-1/runs/1/sidecars/postgres/log">Log</button>
                </li>
            </ul>
        </details>
        <a href="/tasks/DF-1">DF-1</a>
        <h2 id="modal-title">Log of sidecar postgres</h2>
        <label for="name">Name</label>
        <input id="name" type="text">
        <label>Notes <textarea></textarea></label>
    "#;

    #[test]
    fn finds_by_id_and_reads_tag_attributes_and_text() {
        let document = Document::parse(PAGE);
        let section = document.by_id("task-sidecars");
        assert_eq!(section.tag(), "details");
        assert_eq!(section.attr("open"), None);
        assert!(section.text().contains("Sidecars 1"));
        assert!(section.text().contains("running · 2 restarts"));
    }

    #[test]
    fn finds_by_data_attribute() {
        let document = Document::parse(PAGE);
        let count = document.by_attr("data-count", "1");
        assert_eq!(count.text(), "1");
        assert!(count.is_inside(&document.by_id("task-sidecars")));
        assert_eq!(document.all_with_attr("data-count").len(), 1);
        assert!(document.all_with_attr("data-missing").is_empty());
    }

    #[test]
    fn finds_a_button_by_its_aria_label() {
        let document = Document::parse(PAGE);
        let log = document.by_role("button", "Log of sidecar postgres");
        assert_eq!(
            log.attr("hx-get"),
            Some("/tasks/DF-1/runs/1/sidecars/postgres/log")
        );
        // The visible text is not the accessible name when aria-label wins.
        assert_eq!(log.text(), "Log");
    }

    #[test]
    fn finds_a_link_and_a_heading_by_their_text() {
        let document = Document::parse(PAGE);
        assert_eq!(
            document.by_role("link", "DF-1").attr("href"),
            Some("/tasks/DF-1")
        );
        assert_eq!(
            document.by_role("heading", "Log of sidecar postgres").tag(),
            "h2"
        );
    }

    #[test]
    fn finds_a_field_by_its_label() {
        let document = Document::parse(PAGE);
        let name = document.by_role("field", "Name");
        assert_eq!(name.attr("id"), Some("name"));
        let notes = document.by_role("field", "Notes");
        assert_eq!(notes.tag(), "textarea");
    }

    #[test]
    fn is_inside_spans_any_depth() {
        let document = Document::parse(PAGE);
        let section = document.by_id("task-sidecars");
        let log = document.by_role("button", "Log of sidecar postgres");
        assert!(log.is_inside(&section));
        assert!(!section.is_inside(&log));
        assert!(!document.by_role("link", "DF-1").is_inside(&section));
    }

    #[test]
    #[should_panic(expected = "no element with id \"missing\"; found ids:")]
    fn a_missing_id_names_the_ids_found() {
        Document::parse(PAGE).by_id("missing");
    }

    #[test]
    #[should_panic(expected = "no element with data-count=\"2\"; found data-count values:")]
    fn a_missing_attribute_value_names_the_values_found() {
        Document::parse(PAGE).by_attr("data-count", "2");
    }

    #[test]
    #[should_panic(
        expected = "no button with accessible name \"Delete\"; found button candidates:"
    )]
    fn a_missing_role_names_the_candidates() {
        Document::parse(PAGE).by_role("button", "Delete");
    }

    #[test]
    #[should_panic(expected = "several elements match button with accessible name \"A\"")]
    fn several_matches_fail() {
        Document::parse("<button>A</button><button>A</button>").by_role("button", "A");
    }
}
