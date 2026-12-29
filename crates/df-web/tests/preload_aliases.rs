//! The names `web.preloadCodeLanguages` accepts (spec `markdown-rendering`, scenario "Alias in
//! the list"): a name resolves like a fence tag, so an alias and any case name their language,
//! and preloading the list loads those languages at startup.
//!
//! A test binary of its own, like `preload_defaults.rs`: which grammars are loaded is state of
//! the process, and the unit tests of `highlight` load most of the language table, so the
//! observation must not share a process with them.

use df_web::highlight::{loaded_languages, preload};

#[test]
fn an_alias_and_any_case_in_the_list_load_their_languages_at_startup() {
    assert!(
        loaded_languages().is_empty(),
        "a fresh process has loaded no grammar: {:?}",
        loaded_languages()
    );

    // `[py, Rust]`: the alias `py` names Python, the any-case `Rust` names Rust.
    preload(&["py".to_string(), "Rust".to_string()])
        .expect("an alias and any case are valid names");
    assert_eq!(
        loaded_languages(),
        vec!["python", "rust"],
        "the list loads exactly the languages its names resolve to"
    );
}
