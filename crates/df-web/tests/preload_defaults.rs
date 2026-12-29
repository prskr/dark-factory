//! The preloaded languages of `web.preloadCodeLanguages` (spec `markdown-rendering`, scenario
//! "Default languages"): preloading the default list loads exactly the six default languages
//! and no other.
//!
//! A test binary of its own: which grammars are loaded is state of the process, and the unit
//! tests of `highlight` load most of the language table, so the observation must not share a
//! process with them.

use df_core::config::DEFAULT_PRELOAD_CODE_LANGUAGES;
use df_web::highlight::{loaded_languages, preload};

#[test]
fn preloading_the_default_list_loads_exactly_the_default_languages() {
    assert!(
        loaded_languages().is_empty(),
        "a fresh process has loaded no grammar: {:?}",
        loaded_languages()
    );

    let names: Vec<String> = DEFAULT_PRELOAD_CODE_LANGUAGES
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    preload(&names).expect("the default names are valid languages");

    let loaded = loaded_languages();
    let mut expected: Vec<&str> = DEFAULT_PRELOAD_CODE_LANGUAGES.to_vec();
    expected.sort_unstable();
    assert_eq!(
        loaded, expected,
        "preloading the default list loads exactly those languages and no other"
    );
}
