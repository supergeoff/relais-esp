use std::{collections::BTreeSet, env, fs, path::PathBuf};

/// A size in pixels and a weight.
type Style = (u32, u32);

fn main() {
    slint_build::compile_with_config("../ui/phase3.slint", embedded())
        .expect("compile Phase 3 Slint scene");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let badge = out.join("badge.rs");
    slint_build::compile_with_output_path("../ui/badge.slint", &badge, embedded())
        .expect("compile the badge Slint scene");
    // Unlike `compile_with_config`, this does not tell Cargo which files it read.
    for file in [
        "badge.slint",
        "stack_tokens.slint",
        "stack-ui/Figtree-Variable.ttf",
    ] {
        println!("cargo:rerun-if-changed=../ui/{file}");
    }
    println!("cargo:rerun-if-changed=build.rs");
    let generated = fs::read_to_string(&badge).expect("read the badge scene");
    fs::write(&badge, prune(&generated, &used_styles())).expect("write the badge scene");
}

fn embedded() -> slint_build::CompilerConfiguration {
    slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer)
}

/// The sizes and weights the badge draws. Every text of the scene states both, with tokens of
/// Stack, on two lines in a row: anything else fails the build, rather than losing its glyphs.
fn used_styles() -> BTreeSet<Style> {
    let tokens = fs::read_to_string("../ui/stack_tokens.slint").expect("read the tokens");
    let scene = fs::read_to_string("../ui/badge.slint").expect("read the badge scene");
    let value = |line: &str, property: &str| -> u32 {
        let name = line
            .trim()
            .strip_prefix(property)
            .and_then(|rest| rest.strip_prefix(": Stack."))
            .and_then(|rest| rest.strip_suffix(';'))
            .unwrap_or_else(|| panic!("expected `{property}: Stack.…;`, got `{line}`"));
        let declared = format!("> {name}: ");
        let (_, rest) = tokens
            .split_once(&declared)
            .unwrap_or_else(|| panic!("no token {name}"));
        let number = rest.split(['p', ';']).next().unwrap_or_default();
        number.parse().unwrap_or_else(|_| panic!("token {name}"))
    };
    let mut styles = BTreeSet::new();
    let mut lines = scene.lines();
    while let Some(line) = lines.next() {
        // A text without a style of its own would draw with the default one, which is pruned.
        assert!(
            !line.contains("font-weight:") || line.contains("default-"),
            "`font-weight` without its `font-size` before it: `{line}`"
        );
        if line.contains("font-size:") {
            let weight = lines.next().unwrap_or_default();
            styles.insert((value(line, "font-size"), value(weight, "font-weight")));
        }
    }
    let mut rest = scene.as_str();
    while let Some((before, after)) = rest.split_once("Text {") {
        rest = after;
        // `AnswerText {` is a component of its own.
        if before.ends_with(char::is_alphanumeric) {
            continue;
        }
        // Up to the end of the block, whose properties come before any nested one.
        let block = after.split('}').next().unwrap_or_default();
        assert!(
            block.contains("font-size:"),
            "a `Text` without `font-size`: `{block}`"
        );
    }
    styles
}

/// Removes from the fonts that Slint embeds the sizes that a weight never uses. Slint 1.19
/// embeds every size of the scene in every weight of the scene, about 1 MB of glyphs that
/// nothing draws. It has no option for this, so the generated code is filtered.
fn prune(source: &str, styles: &BTreeSet<Style>) -> String {
    let mut out = String::with_capacity(source.len());
    let mut kept = BTreeSet::new();
    let mut rest = source;
    while let Some(start) = rest.find("static GLYPHS") {
        let (before, table) = rest.split_at(start);
        out.push_str(before);
        let value = table.find('=').expect("the value of GLYPHS");
        let open = value + table[value..].find('[').expect("the array of GLYPHS");
        let (entries, end) = split_array(&table[open..]);
        let after = &table[open + end..];
        let weight = number_after(after, "weight :");
        let entries: Vec<&str> = entries
            .into_iter()
            .filter(|entry| {
                let style = (number_after(entry, "pixel_size :"), weight);
                styles.contains(&style) && kept.insert(style)
            })
            .collect();
        assert!(!entries.is_empty(), "no size left for the weight {weight}");
        out.push_str(&format!(
            "static GLYPHS : [sp :: BitmapGlyphs ; {}usize] = [{}]",
            entries.len(),
            entries.join(",")
        ));
        rest = after;
    }
    out.push_str(rest);
    assert!(&kept == styles, "embedded {kept:?}, wanted {styles:?}");
    out
}

/// The number that follows `name`, whatever the spaces.
fn number_after(text: &str, name: &str) -> u32 {
    let (_, rest) = text.split_once(name).unwrap_or_else(|| panic!("no {name}"));
    let digits = rest.trim_start();
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end]
        .parse()
        .unwrap_or_else(|_| panic!("number of {name}"))
}

/// The elements of the array that `text` starts with, and the length of the array.
fn split_array(text: &str) -> (Vec<&str>, usize) {
    let bytes = text.as_bytes();
    let (mut depth, mut from, mut at) = (0, 1, 0);
    let mut entries = Vec::new();
    while at < bytes.len() {
        match bytes[at] {
            b'[' | b'{' | b'(' => depth += 1,
            b']' | b'}' | b')' => depth -= 1,
            b',' if depth == 1 => {
                entries.push(&text[from..at]);
                from = at + 1;
            }
            // Literals hold brackets and commas.
            quote @ (b'"' | b'\'') => {
                at += 1;
                while bytes[at] != quote {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            _ => {}
        }
        at += 1;
        if depth == 0 {
            entries.push(&text[from..at - 1]);
            entries.retain(|entry| !entry.trim().is_empty());
            return (entries, at);
        }
    }
    panic!("an array without an end");
}
