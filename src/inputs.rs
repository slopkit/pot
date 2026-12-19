//! The inputs a profile's `devenv.yaml` declares.
//!
//! `pot up` overrides one input per profile repo with the thread's worktree,
//! and devenv refuses to override an input `devenv.yaml` does not declare
//! ("Input <repo> does not exist so it can't be overridden"). A profile may
//! list a repo only so its worktree is in the thread, without the profile's
//! Nix reading it, so pot overrides only the repos declared as inputs.
//!
//! This reads only the top-level `inputs:` mapping, in block or flow style,
//! which is all `devenv.yaml` needs; it is not a YAML parser.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

/// Input names declared in `<dir>/devenv.yaml`; empty when the file is missing.
pub fn read(dir: &Path) -> io::Result<BTreeSet<String>> {
    match fs::read_to_string(dir.join("devenv.yaml")) {
        Ok(text) => Ok(parse(&text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(e) => Err(e),
    }
}

/// Input names declared in the text of a `devenv.yaml`.
pub fn parse(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut lines = text.lines().map(strip_comment).peekable();
    while let Some(line) = lines.next() {
        if indent(line) != 0 {
            continue;
        }
        let Some(rest) = line.trim_end().strip_prefix("inputs:") else {
            continue;
        };
        let rest = rest.trim();
        if rest.starts_with('{') {
            // Flow style, possibly over several lines: inputs: { a: {...}, b: {...} }
            let mut flow = rest.to_string();
            while depth(&flow) > 0 {
                match lines.next() {
                    Some(next) => {
                        flow.push(' ');
                        flow.push_str(next.trim());
                    }
                    None => break,
                }
            }
            names.extend(flow_keys(&flow));
            continue;
        }
        if !rest.is_empty() {
            continue;
        }
        // Block style: the keys at the first indent below `inputs:`.
        let mut key_indent = None;
        while let Some(next) = lines.peek() {
            if next.trim().is_empty() {
                lines.next();
                continue;
            }
            let i = indent(next);
            if i == 0 {
                break;
            }
            let key_indent = *key_indent.get_or_insert(i);
            if i == key_indent {
                if let Some(key) = key_of(next.trim()) {
                    names.insert(key);
                }
            }
            lines.next();
        }
    }
    names
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The line without a `#` comment. A `#` inside quotes, or one not after
/// whitespace (as in a URL fragment), is kept.
fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    let mut prev = ' ';
    for (i, c) in line.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '#') if prev.is_whitespace() => return &line[..i],
            _ => {}
        }
        prev = c;
    }
    line
}

/// The key of a `key: value` or `key:` entry, unquoted.
fn key_of(entry: &str) -> Option<String> {
    let entry = entry.trim();
    for q in ['"', '\''] {
        if let Some(rest) = entry.strip_prefix(q) {
            let end = rest.find(q)?;
            let after = rest[end + 1..].trim_start();
            return after.starts_with(':').then(|| rest[..end].to_string());
        }
    }
    let (key, _) = entry.split_once(':')?;
    let key = key.trim();
    (!key.is_empty()).then(|| key.to_string())
}

/// Open `{`/`[` minus closed ones, outside quotes.
fn depth(text: &str) -> i32 {
    let mut d = 0;
    let mut quote = None;
    for c in text.chars() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '{' | '[') => d += 1,
            (None, '}' | ']') => d -= 1,
            _ => {}
        }
    }
    d
}

/// The keys of the outermost flow mapping in `text`.
fn flow_keys(text: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut d = 0;
    let mut quote = None;
    let mut entry = String::new();
    for c in text.chars() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '{' | '[') => {
                d += 1;
                if d == 1 {
                    continue;
                }
            }
            (None, '}' | ']') => {
                d -= 1;
                if d == 0 {
                    keys.extend(key_of(&entry));
                    entry.clear();
                    continue;
                }
            }
            (None, ',') if d == 1 => {
                keys.extend(key_of(&entry));
                entry.clear();
                continue;
            }
            _ => {}
        }
        if d >= 1 {
            entry.push(c);
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<String> {
        parse(text).into_iter().collect()
    }

    #[test]
    fn block_inputs_are_the_keys_one_level_down() {
        let text = "\
inputs:
  nixpkgs:
    url: github:cachix/devenv-nixpkgs/rolling
  # a comment
  ui:
    url: path:../../repos/ui
    flake: false

  \"site\": { url: path:../../repos/site, flake: false }
imports: [ui]
";
        assert_eq!(names(text), ["nixpkgs", "site", "ui"]);
    }

    #[test]
    fn flow_inputs_on_one_or_several_lines() {
        assert!(names("inputs: {}\n").is_empty());
        assert_eq!(
            names("inputs: { a: { url: \"path:x#y\" }, b: {url: z} }\n"),
            ["a", "b"]
        );
        assert_eq!(
            names("inputs: {\n  a: { url: x },\n  b: { url: y }\n}\nallowUnfree: true\n"),
            ["a", "b"]
        );
    }

    #[test]
    fn nothing_outside_the_top_level_inputs_counts() {
        let text = "\
imports:
  - inputs
nested:
  inputs:
    a: {}
";
        assert!(names(text).is_empty());
        assert!(names("").is_empty());
    }

    #[test]
    fn a_hash_in_a_url_is_not_a_comment() {
        assert_eq!(
            names("inputs:\n  a:\n    url: git+https://x/y?ref=main#sub # note\n  b: # trailing\n    url: z\n"),
            ["a", "b"]
        );
    }
}
