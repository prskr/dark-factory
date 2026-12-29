//! The inputs of the table in design D2 of the change `arborium-highlighting` that stopped the
//! process with the unpatched grammar crates of `arborium` 2.18.2. The workspace pins the fixed
//! crates of <https://github.com/prskr/arborium-fixed-grammars> in `[patch.crates-io]` (task 1.2);
//! these tests parse every input of the table with them. A memory error aborts the test process,
//! so a green run is the assertion. The same tests segfault against the unpatched crates.

use arborium::tree_sitter::{Language, Parser};

fn parses(language: Language, input: &str) {
    let mut parser = Parser::new();
    parser.set_language(&language).unwrap();
    assert!(parser.parse(input, None).is_some(), "parse returned None");
}

#[test]
fn markdown_block_markers_parse_without_a_memory_error() {
    // 255 times `> ` or `- ` (510 bytes) wrote outside the 1024-byte serialization buffer.
    parses(
        arborium::lang_markdown::language().into(),
        &"> ".repeat(255),
    );
    parses(
        arborium::lang_markdown::language().into(),
        &"- ".repeat(255),
    );
}

#[test]
fn yaml_dashes_parse_without_a_memory_error() {
    // 254 times `- ` (508 bytes) wrote outside the serialization buffer.
    parses(arborium::lang_yaml::language().into(), &"- ".repeat(254));
}

#[test]
fn python_indentation_with_an_open_string_parses_without_a_memory_error() {
    // About 520 levels of indentation and an open string wrote one byte outside the buffer.
    let mut input = String::new();
    for level in 0..520 {
        input.push_str(&"    ".repeat(level));
        input.push_str("if x:\n");
    }
    input.push_str(&"    ".repeat(520));
    input.push_str("x = \"");
    parses(arborium::lang_python::language().into(), &input);
}

#[test]
fn ruby_heredoc_with_a_long_name_parses_without_a_memory_error() {
    // A heredoc name of 256 to 1019 characters truncated the saved length to one byte; at 1019
    // characters the write also overflowed the buffer.
    for length in [256, 300, 1019] {
        let name = "E".repeat(length);
        let input = format!("x = <<{name}\nbody\n{name}\n");
        parses(arborium::lang_ruby::language().into(), &input);
    }
}

#[test]
fn php_closed_heredoc_parses_without_a_memory_error() {
    // Every closed heredoc removed the heredoc several times and crashed the process.
    parses(
        arborium::lang_php::language().into(),
        "<?php\n$s = <<<EOT\na\nEOT;\n",
    );
}
