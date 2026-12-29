# Instructions for Peter Kurfer: the repository with the five fixed grammar crates

This artifact is the first part of task 1.2 of the change `arborium-highlighting` (design D2). Five grammar crates of `arborium` 2.18.2 have a memory error in their C scanner that stops the process on small inputs. Until an `arborium` release contains the fixes, Dark Factory pins a commit of a small GitHub repository that you provide, through `[patch.crates-io]` and one `allow-git` entry in `deny.toml`. This document holds the exact steps, the five patches and a check command. Every step was tried in an empty local repository first (see "Dry run" at the end).

## What the repository must look like

- **Public**, so that `cargo`, Bazel, CI and sandboxes can fetch it without credentials.
- **One directory per crate** with the files from crates.io, the same name and the same version 2.18.2. Otherwise `[patch.crates-io]` does not use it. No Cargo workspace is needed: `cargo` finds a crate in a Git repository by its name (verified with cargo 1.100.1 against a local repository with this layout).
- **The fix of each crate as a commit of its own**, after a commit with the unchanged files. So everyone can see what is different.
- **The license texts of the five original grammars** (all MIT), because the published crates do not contain them.
- **A README** that says why the repository exists, links the `arborium` issues, and says that it is deleted after the release with the fixes.
- **A default branch without force pushes**, because Dark Factory pins a commit.

## Steps

### 1. Create the repository

On GitHub: a new **public** repository, default branch `main`. Do not enable force pushes on the default branch (Dark Factory pins a commit of it). Name suggestion: `arborium-fixed-grammars`.

### 2. Clone it and download the five crates

```bash
git clone git@github.com:<your-user>/arborium-fixed-grammars.git
cd arborium-fixed-grammars

for c in arborium-markdown arborium-yaml arborium-python arborium-ruby arborium-php; do
  curl -sSL "https://static.crates.io/crates/$c/$c-2.18.2.crate" -o "$c.crate"
  mkdir "$c"
  tar -xzf "$c.crate" -C "$c" --strip-components=1
  rm "$c.crate"
done
```

Each directory now holds one crate exactly as published on crates.io, at the top level of the directory (so `arborium-markdown/Cargo.toml` exists, not `arborium-markdown/arborium-markdown-2.18.2/Cargo.toml`).

### 3. Commit the unchanged files

```bash
git add -A
git commit -m "The five crates as published on crates.io, version 2.18.2"
```

### 4. Apply each fix and commit it separately

Save each of the five patches below as a file (for example `1-markdown.patch`), then from the repository root:

```bash
git apply 1-markdown.patch
git add arborium-markdown/grammar/scanner.c
git commit -m "arborium-markdown: cap the open block stack at the serialization buffer size"
```

Repeat with the other four patches, each with its own commit (the commit messages are named above each patch). `git apply` must run from the repository root; `patch -p1` works too.

### 5. Add the license texts and the README

```bash
curl -sSL -o arborium-markdown/LICENSE https://raw.githubusercontent.com/MDeiml/tree-sitter-markdown/master/LICENSE
curl -sSL -o arborium-yaml/LICENSE https://raw.githubusercontent.com/tree-sitter-grammars/tree-sitter-yaml/master/LICENSE
curl -sSL -o arborium-python/LICENSE https://raw.githubusercontent.com/tree-sitter/tree-sitter-python/master/LICENSE
curl -sSL -o arborium-ruby/LICENSE https://raw.githubusercontent.com/tree-sitter/tree-sitter-ruby/master/LICENSE
curl -sSL -o arborium-php/LICENSE https://raw.githubusercontent.com/tree-sitter/tree-sitter-php/master/LICENSE
```

Save the README below as `README.md` in the repository root, then:

```bash
git add -A
git commit -m "Add the MIT license texts of the five original grammars and a README"
```

### 6. Run the check

Save the check script below as `check.sh` (inside or outside the repository; it writes nothing into the repository) and run it against the repository root:

```bash
bash check.sh .        # or: bash check.sh /path/to/arborium-fixed-grammars
```

It checks the structure, that every file matches a fresh download from crates.io except the patched file and the LICENSE, and that the input that crashed each unpatched crate now parses without an error under the address sanitizer. It exits 0 only when everything passes. It needs `bash`, `curl`, `tar`, `cc` with `-fsanitize=address` and `python3` (only to generate the test inputs).

### 7. Push and send the address and the commit

```bash
git push -u origin main
git rev-parse HEAD
```

Send the implementer:

1. the **HTTPS address** of the repository (public, no credentials needed), and
2. the **full commit hash** of the branch head that the check passed on.

Dark Factory will pin exactly that commit in `[patch.crates-io]` and in `allow-git` of `deny.toml`.

## The five patches

### Patch 1: arborium-markdown — commit message `arborium-markdown: cap the open block stack at the serialization buffer size`

255 nested block markers (`> ` or `- `, 510 bytes) made `serialize()` write past the 1024-byte serialization buffer of the runtime. Fixed upstream in `tree-sitter-md` 0.5.4; this patch is the minimal equivalent: never open more blocks than fit the buffer, so the serialized state always fits and `serialize`/`deserialize` stay symmetric.

```diff
diff --git a/arborium-markdown/grammar/scanner.c b/arborium-markdown/grammar/scanner.c
index c7103cb..7b0cb5d 100644
--- a/arborium-markdown/grammar/scanner.c
+++ b/arborium-markdown/grammar/scanner.c
@@ -218,7 +218,16 @@ typedef struct {
     bool simulate;
 } Scanner;
 
+/* The serialized state is 5 bytes followed by the open blocks. No new blocks
+   are opened once there are this many, so the state always fits the
+   serialization buffer of the runtime (TREE_SITTER_SERIALIZATION_BUFFER_SIZE,
+   1024 bytes). Without this limit, 255 nested blocks overflow the buffer. */
+#define MAX_OPEN_BLOCKS ((TREE_SITTER_SERIALIZATION_BUFFER_SIZE - 5) / sizeof(Block))
+
 static void push_block(Scanner *s, Block b) {
+    if (s->open_blocks.size >= MAX_OPEN_BLOCKS) {
+        return;
+    }
     if (s->open_blocks.size == s->open_blocks.capacity) {
         s->open_blocks.capacity =
             s->open_blocks.capacity ? s->open_blocks.capacity << 1 : 8;
```

### Patch 2: arborium-yaml — commit message `arborium-yaml: require room for a whole entry before serializing it`

254 times `- ` (508 bytes) made `serialize()` write past the buffer: the loop guard checked only `size < 1024` before writing two `int16_t` values (4 bytes). This is the fix of upstream pull request 47 (issue 48, `tree-sitter-grammars/tree-sitter-yaml`).

```diff
diff --git a/arborium-yaml/grammar/scanner.c b/arborium-yaml/grammar/scanner.c
index 7168d53..2a7c424 100644
--- a/arborium-yaml/grammar/scanner.c
+++ b/arborium-yaml/grammar/scanner.c
@@ -177,7 +177,7 @@ static unsigned serialize(Scanner *scanner, char *buffer) {
     int16_t *typ_itr = scanner->ind_typ_stk.contents + 1;
     int16_t *typ_end = scanner->ind_typ_stk.contents + scanner->ind_typ_stk.size;
     int16_t *len_itr = scanner->ind_len_stk.contents + 1;
-    for (; typ_itr != typ_end && size < TREE_SITTER_SERIALIZATION_BUFFER_SIZE; ++typ_itr, ++len_itr) {
+    for (; typ_itr != typ_end && size + 2 * sizeof(int16_t) <= TREE_SITTER_SERIALIZATION_BUFFER_SIZE; ++typ_itr, ++len_itr) {
         *(int16_t *)&buffer[size] = *typ_itr;
         size += sizeof(int16_t);
         *(int16_t *)&buffer[size] = *len_itr;
```

### Patch 3: arborium-python — commit message `arborium-python: require room for a whole indent before serializing it`

About 520 levels of indentation with an open string made `serialize()` write one byte past the buffer: the loop guard checked only `size < 1024` before writing two bytes, and an open string makes the header 3 bytes, so `size` can reach 1023. This is the fix suggested in upstream issue 350 (`tree-sitter/tree-sitter-python`).

```diff
diff --git a/arborium-python/grammar/scanner.c b/arborium-python/grammar/scanner.c
index 1fc77cd..91678fd 100644
--- a/arborium-python/grammar/scanner.c
+++ b/arborium-python/grammar/scanner.c
@@ -380,7 +380,7 @@ unsigned tree_sitter_python_external_scanner_serialize(void *payload, char *buff
     size += delimiter_count;
 
     uint32_t iter = 1;
-    for (; iter < scanner->indents.size && size < TREE_SITTER_SERIALIZATION_BUFFER_SIZE; ++iter) {
+    for (; iter < scanner->indents.size && size + 2 <= TREE_SITTER_SERIALIZATION_BUFFER_SIZE; ++iter) {
         uint16_t indent_value = *array_get(&scanner->indents, iter);
         buffer[size++] = (char)(indent_value & 0xFF);
         buffer[size++] = (char)((indent_value >> 8) & 0xFF);
```

### Patch 4: arborium-ruby — commit message `arborium-ruby: save the heredoc word length as uint32_t`

A heredoc name of 256 to 1019 characters truncated the saved word length to one byte and desynchronized `deserialize()` (assert `size == length`); at 1019 characters the write also overflowed the buffer, because the guard counted 2 header bytes where 4 are written. This is the fix on the main branch of `tree-sitter/tree-sitter-ruby` (issues 269 and 300), not yet released.

```diff
diff --git a/arborium-ruby/grammar/scanner.c b/arborium-ruby/grammar/scanner.c
index 5fb4f97..d583585 100644
--- a/arborium-ruby/grammar/scanner.c
+++ b/arborium-ruby/grammar/scanner.c
@@ -107,13 +107,14 @@ static inline unsigned serialize(Scanner *scanner, char *buffer) {
     buffer[size++] = (char)scanner->open_heredocs.size;
     for (uint32_t i = 0; i < scanner->open_heredocs.size; i++) {
         Heredoc *heredoc = array_get(&scanner->open_heredocs, i);
-        if (size + 2 + heredoc->word.size >= TREE_SITTER_SERIALIZATION_BUFFER_SIZE) {
+        if (size + 3 + sizeof(uint32_t) + heredoc->word.size >= TREE_SITTER_SERIALIZATION_BUFFER_SIZE) {
             return 0;
         }
         buffer[size++] = (char)heredoc->end_word_indentation_allowed;
         buffer[size++] = (char)heredoc->allows_interpolation;
         buffer[size++] = (char)heredoc->started;
-        buffer[size++] = (char)heredoc->word.size;
+        memcpy(&buffer[size], &heredoc->word.size, sizeof(uint32_t));
+        size += sizeof(uint32_t);
         memcpy(&buffer[size], heredoc->word.contents, heredoc->word.size);
         size += heredoc->word.size;
     }
@@ -149,7 +150,9 @@ static inline void deserialize(Scanner *scanner, const char *buffer, unsigned le
         heredoc.started = buffer[size++];
 
         heredoc.word = (String)array_new();
-        uint8_t word_length = buffer[size++];
+        uint32_t word_length;
+        memcpy(&word_length, &buffer[size], sizeof(uint32_t));
+        size += sizeof(uint32_t);
         array_reserve(&heredoc.word, word_length);
         memcpy(heredoc.word.contents, &buffer[size], word_length);
         heredoc.word.size = word_length;
```

### Patch 5: arborium-php — commit message `arborium-php: pop the finished heredoc once before deleting it`

`array_delete` is a macro that uses its argument several times, so `array_delete(&array_pop(&scanner->heredocs).word)` popped the heredoc once per use and the array size wrapped below zero: every closed heredoc crashed the process. Fixed in `tree-sitter-php` 0.25.2; see `bearcove/arborium` issue 229.

```diff
diff --git a/arborium-php/grammar/common/scanner.h b/arborium-php/grammar/common/scanner.h
index e16a21e..16a05bf 100644
--- a/arborium-php/grammar/common/scanner.h
+++ b/arborium-php/grammar/common/scanner.h
@@ -465,7 +465,8 @@ static bool scan(Scanner *scanner, TSLexer *lexer, const bool *valid_symbols) {
         array_delete(&word);
 
         lexer->mark_end(lexer);
-        array_delete(&array_pop(&scanner->heredocs).word);
+        Heredoc finished = array_pop(&scanner->heredocs);
+        array_delete(&finished.word);
         return true;
     }
 
```

## The README

Save as `README.md` in the repository root:

````markdown
# Fixed arborium grammar crates

This repository holds five grammar crates of [arborium](https://github.com/bearcove/arborium) 2.18.2 exactly as published on crates.io, each with one small fix for a memory error in its C scanner. The first commit holds the unchanged crates, then one commit per fix, so every difference is visible.

Dark Factory pins a commit of this repository in `[patch.crates-io]` until an arborium release contains the five fixes. **The repository is deleted after that release.**

| Crate | Memory error in 2.18.2 | Fix here | Upstream |
|---|---|---|---|
| `arborium-markdown` | `serialize()` writes past the 1024-byte buffer of the runtime with 255 nested block markers (`> ` or `- `) | cap the open block stack so the state always fits the buffer | fixed in `tree-sitter-md` 0.5.4 ([MDeiml/tree-sitter-markdown](https://github.com/MDeiml/tree-sitter-markdown)) |
| `arborium-yaml` | `serialize()` writes past the buffer with deeply nested block mappings (254 times `- `) | require room for a whole entry before writing it | [tree-sitter-grammars/tree-sitter-yaml#48](https://github.com/tree-sitter-grammars/tree-sitter-yaml/issues/48), [PR 47](https://github.com/tree-sitter-grammars/tree-sitter-yaml/pull/47), [PR 53](https://github.com/tree-sitter-grammars/tree-sitter-yaml/pull/53) |
| `arborium-python` | `serialize()` writes one byte past the buffer with about 520 levels of indentation and an open string | require room for a whole indent before writing it | [tree-sitter/tree-sitter-python#350](https://github.com/tree-sitter/tree-sitter-python/issues/350) |
| `arborium-ruby` | a heredoc name of 256 to 1019 characters truncates the saved word length to one byte and desynchronizes `deserialize()`; at 1019 characters the write also overflows the buffer | save the word length as `uint32_t` and count all header bytes in the guard | on the main branch of [tree-sitter/tree-sitter-ruby](https://github.com/tree-sitter/tree-sitter-ruby), not released ([issues 269](https://github.com/tree-sitter/tree-sitter-ruby/issues/269), [300](https://github.com/tree-sitter/tree-sitter-ruby/issues/300)) |
| `arborium-php` | `array_delete(&array_pop(&scanner->heredocs).word)` pops the heredoc once per macro use, so every closed heredoc crashes the process | pop once into a variable, then delete | fixed in `tree-sitter-php` 0.25.2, [bearcove/arborium#229](https://github.com/bearcove/arborium/issues/229) |

Each crate directory also holds the MIT license text of its original grammar, which the published crates do not contain.

The fixes were checked with the address sanitizer: the inputs above crash the unpatched crates and parse without an error after the fix.
````

## The check script

Save as `check.sh` and run `bash check.sh <repository-root>` (default: current directory):

```bash
#!/bin/bash
# Checks the repository with the five fixed arborium grammar crates.
#
# Usage: bash check.sh [repository-root]     (default: current directory)
#
# The check has three parts:
#   1. Structure: the five crate directories exist and carry the name and
#      version 2.18.2 of the crates.io crates, so that [patch.crates-io]
#      uses them.
#   2. Fidelity: every file matches a fresh download from crates.io, except
#      the one patched file per crate and the added LICENSE.
#   3. Fixes: each grammar is built with the tree-sitter runtime and the
#      address sanitizer, and the input that crashed the unpatched crate
#      must parse without an error.
#
# Needs: bash, curl, tar, cc with -fsanitize=address, and python3 only for
# generating the test inputs. Run from anywhere; nothing is written into the
# repository.
set -u

REPO="${1:-.}"
CRATES="arborium-markdown arborium-yaml arborium-python arborium-ruby arborium-php"
VERSION="2.18.2"
FAIL=0

say() { printf '%s\n' "$*"; }
fail() { say "FAIL: $*"; FAIL=1; }

# ---------------------------------------------------------------- structure
say "== 1. structure =="
for c in $CRATES; do
    if [ ! -d "$REPO/$c" ]; then
        fail "missing directory $c"
        continue
    fi
    name=$(grep -m1 '^name = ' "$REPO/$c/Cargo.toml" | cut -d'"' -f2)
    version=$(grep -m1 '^version = ' "$REPO/$c/Cargo.toml" | cut -d'"' -f2)
    if [ "$name" != "$c" ] || [ "$version" != "$VERSION" ]; then
        fail "$c: Cargo.toml has name=$name version=$version, expected name=$c version=$VERSION"
    else
        say "ok: $c $version"
    fi
    if [ ! -f "$REPO/$c/LICENSE" ]; then
        fail "$c: missing LICENSE"
    fi
done
[ -f "$REPO/README.md" ] || fail "missing README.md"

# ---------------------------------------------------------------- fidelity
say "== 2. fidelity to crates.io =="
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

# crate -> file that may differ from crates.io
patched_file() {
    case "$1" in
        arborium-php) echo "grammar/common/scanner.h" ;;
        *) echo "grammar/scanner.c" ;;
    esac
}

for c in $CRATES; do
    [ -d "$REPO/$c" ] || continue
    curl -sSL --max-time 120 -o "$TMP/$c.crate" "https://static.crates.io/crates/$c/$c-$VERSION.crate" \
        || { fail "$c: download failed"; continue; }
    mkdir -p "$TMP/$c" && tar -xzf "$TMP/$c.crate" -C "$TMP/$c" --strip-components=1
    expected="$(patched_file "$c")"
    while IFS= read -r line; do
        case "$line" in
            "Only in $REPO/$c: LICENSE") ;;
            "Files $REPO/$c/$expected and $TMP/$c/$expected differ") ;;
            *) fail "$c: unexpected difference: $line" ;;
        esac
    done < <(diff -r -q "$REPO/$c" "$TMP/$c" 2>&1)
    say "ok: $c matches crates.io except $expected and LICENSE"
done

# ---------------------------------------------------------------- fixes
say "== 3. fixes under the address sanitizer =="

# The tree-sitter runtime, vendored in the arborium-tree-sitter crate.
curl -sSL --max-time 120 -o "$TMP/rt.crate" "https://static.crates.io/crates/arborium-tree-sitter/arborium-tree-sitter-$VERSION.crate" \
    || { fail "runtime download failed"; exit 1; }
mkdir -p "$TMP/rt" && tar -xzf "$TMP/rt.crate" -C "$TMP/rt" --strip-components=1
RT="$TMP/rt"

cat > "$TMP/main.c" <<'EOF'
#include <stdio.h>
#include <stdlib.h>
#include "tree_sitter/api.h"

const TSLanguage *LANGUAGE_FN(void);

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    FILE *f = fopen(argv[1], "rb");
    if (!f) return 2;
    fseek(f, 0, SEEK_END);
    long len = ftell(f);
    fseek(f, 0, SEEK_SET);
    char *buf = malloc((size_t)len + 1);
    if (fread(buf, 1, (size_t)len, f) != (size_t)len) return 2;
    fclose(f);
    TSParser *parser = ts_parser_new();
    if (!ts_parser_set_language(parser, LANGUAGE_FN())) return 2;
    TSTree *tree = ts_parser_parse_string(parser, NULL, buf, (uint32_t)len);
    if (!tree) return 1;
    ts_tree_delete(tree);
    ts_parser_delete(parser);
    free(buf);
    return 0;
}
EOF

build() { # language crate-dir
    local lang="$1" dir="$2"
    cc -fsanitize=address -g -O1 -w \
        -DLANGUAGE_FN=tree_sitter_"$lang" \
        -I"$RT/include" -I"$RT/src" \
        -I"$dir/grammar/src" -I"$dir/grammar/src/tree_sitter" -I"$dir/grammar" \
        "$TMP/main.c" "$RT/src/lib.c" "$dir/grammar/src/parser.c" "$dir/grammar/scanner.c" \
        -o "$TMP/test-$lang" -lm 2>"$TMP/build-$lang.log" \
        || { fail "$lang: build failed:"; tail -5 "$TMP/build-$lang.log"; return 1; }
}

run() { # language input-file description
    local lang="$1" input="$2" desc="$3"
    [ -x "$TMP/test-$lang" ] || return 1
    ASAN_OPTIONS=detect_leaks=0 timeout 120 "$TMP/test-$lang" "$input" >"$TMP/out-$lang.log" 2>&1
    local rc=$?
    if [ $rc -ne 0 ]; then
        fail "$lang: $desc crashed (exit $rc): $(head -2 "$TMP/out-$lang.log")"
    else
        say "ok: $lang: $desc parses without an error"
    fi
}

# The inputs that crash the unpatched crates (design D2 of the change
# arborium-highlighting in Dark Factory).
python3 - "$TMP" <<'EOF'
import sys
tmp = sys.argv[1]
open(tmp + "/md.txt", "w").write("> " * 255)
open(tmp + "/yaml.txt", "w").write("- " * 254)
lines = ["    " * i + "if x:" for i in range(520)]
lines.append("    " * 520 + 'x = "')
open(tmp + "/py.txt", "w").write("\n".join(lines) + "\n")
name = "E" * 300
open(tmp + "/rb.txt", "w").write("x = <<" + name + "\nbody\n" + name + "\n")
name = "E" * 1019
open(tmp + "/rb2.txt", "w").write("x = <<" + name + "\nbody\n" + name + "\n")
open(tmp + "/php.txt", "w").write("<?php\n$s = <<<EOT\na\nEOT;\n")
EOF

for c in $CRATES; do
    [ -d "$REPO/$c" ] || continue
    lang=${c#arborium-}
    build "$lang" "$REPO/$c" || continue
done

run markdown "$TMP/md.txt" "255 nested block markers"
run yaml "$TMP/yaml.txt" "254 nested dashes"
run python "$TMP/py.txt" "520 indentation levels and an open string"
run ruby "$TMP/rb.txt" "heredoc name of 300 characters"
run ruby "$TMP/rb2.txt" "heredoc name of 1019 characters"
run php "$TMP/php.txt" "a closed heredoc"

say ""
if [ $FAIL -eq 0 ]; then
    say "ALL CHECKS PASSED"
else
    say "CHECKS FAILED"
fi
exit $FAIL
```

## Dry run

The implementer tried every step in an empty local repository outside the working tree before writing this document:

- All five memory errors were reproduced with the unpatched crates under the address sanitizer (gcc 15.3): the inputs of the table above abort in `ts_parser__external_scanner_serialize` (`length <= 1024`), in the Ruby `deserialize` assert, or segfault (PHP).
- The five patches above were applied with `git apply` to a fresh extraction, one commit each; the result is byte-identical to the dry-run repository.
- With the patches, all crashing inputs parse without an error; 2600 random fuzz inputs over the five grammars produced no crash; 92 real Markdown and YAML files of this repository parse identically before and after the patches.
- The check script exits 0 on the fixed repository and exits 1 on the unpatched one (all six fix checks fail there).
- `cargo` 1.100.1 resolves each crate by name from its directory in the Git repository, and `[patch.crates-io]` with the Git source builds the patched crate (verified with a local `file://` repository of this layout).
