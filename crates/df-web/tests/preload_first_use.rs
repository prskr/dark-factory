//! The languages outside the preloaded set (spec `markdown-rendering`, scenario "Language of
//! the operator's domain"): preloading `[rust, sql]` loads exactly those two, and a fence
//! tagged `python` is still highlighted on first use, loading Python then.
//!
//! A test binary of its own, like `preload_defaults.rs`: which grammars are loaded is state of
//! the process, and the unit tests of `highlight` load most of the language table, so the
//! observation must not share a process with them.

use df_web::highlight::{Budget, loaded_languages, parts, preload};

#[test]
fn a_language_outside_the_preloaded_set_highlights_on_first_use() {
    assert!(
        loaded_languages().is_empty(),
        "a fresh process has loaded no grammar: {:?}",
        loaded_languages()
    );

    preload(&["rust".to_string(), "sql".to_string()]).expect("rust and sql are valid names");
    assert_eq!(
        loaded_languages(),
        vec!["rust", "sql"],
        "preloading loads exactly the named languages"
    );

    // A fence tagged `python` is highlighted on first use, with classes, and loads Python then.
    let text = "def greet(name):\n    return f\"hi {name}\"\n";
    let parts = parts("python", text, &Budget::default()).expect("python is known");
    assert!(
        parts.iter().any(|part| part.class == "hl-keyword"),
        "the python fence gets classes: {parts:?}"
    );
    assert!(parts.iter().any(|part| part.class == "hl-string"));
    assert_eq!(
        loaded_languages(),
        vec!["python", "rust", "sql"],
        "first use loads python on top of the preloaded set"
    );
}
