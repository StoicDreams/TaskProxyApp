//! A SQL block's variables, each given a field of its own under the block (2026-12-18):
//!
//! - `{name}` outside quotes and comments, or `{name = 'example'}` with an example value, is sent as a parameter
//!   (`with_parameters`), never pasted into the text.
//! - In a PostgreSQL `DO` block, which can't take parameters, each `DECLARE` line set to a plain value
//!   (`v_email text := 'someone@example.com';`, a number, true, false or null) is one, with that value as its example
//!   and a `--` comment after it as its help. Its field's value replaces the value written, quoted as text so nothing
//!   typed can end the string or the block (`fill_declared`).

use super::{Lexing, code_chars, dollar_tag, name_char, readings};
use regex::Regex;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::LazyLock;

/// A variable a SQL block uses: its name, the example value written with it (None for none, or null), its help, and
/// whether it's a `DECLARE` line's rather than a parameter.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlVariable {
    pub name: String,
    pub example: Option<String>,
    pub help: String,
    pub declared: bool,
}

/// A `{name}` or `{name = example}` starting at `i` (a `{` that's code): its name, its example, and where it ends.
pub(super) fn placeholder_at(chars: &[(char, bool)], i: usize) -> Option<(String, Option<String>, usize)> {
    if chars.get(i) != Some(&('{', true)) {
        return None;
    }
    let mut at = i + 1;
    let mut name = String::new();
    while let Some(&(c, true)) = chars.get(at) {
        let fits = if name.is_empty() { c.is_ascii_alphabetic() || c == '_' } else { c.is_ascii_alphanumeric() || c == '_' || c == '-' };
        if !fits {
            break;
        }
        name.push(c);
        at += 1;
    }
    if name.is_empty() {
        return None;
    }
    let skip = |at: &mut usize| {
        while chars.get(*at).is_some_and(|&(c, _)| c == ' ' || c == '\t') {
            *at += 1;
        }
    };
    skip(&mut at);
    match chars.get(at) {
        Some(&('}', true)) => Some((name, None, at + 1)),
        Some(&('=', true)) => {
            at += 1;
            let mut written = String::new();
            loop {
                match chars.get(at) {
                    Some(&('}', true)) => break,
                    Some(&('\n', _)) | None => return None,
                    Some(&(c, _)) => written.push(c),
                }
                at += 1;
            }
            Some((name, literal(written.trim()).unwrap_or_else(|| Some(written.trim().to_string())), at + 1))
        }
        _ => None,
    }
}

/// A plain value as written in SQL: `'text'` (a quote written twice is one), a number, true or false as their text,
/// and null as None. Anything else isn't one.
fn literal(written: &str) -> Option<Option<String>> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[-+]?\d+(\.\d+)?$").unwrap_or_else(|_| unreachable!()));
    if let Some(inside) = written.strip_prefix('\'').and_then(|w| w.strip_suffix('\'')).filter(|_| written.len() >= 2) {
        // (Only quotes written twice inside: one alone would have ended it)
        if inside.replace("''", "").contains('\'') {
            return None;
        }
        return Some(Some(inside.replace("''", "'")));
    }
    // (PostgreSQL's E'' string, with its backslash escapes: as `quoted` writes values)
    if let Some(inside) = written.strip_prefix(['E', 'e']).and_then(|w| w.strip_prefix('\'')).and_then(|w| w.strip_suffix('\'')) {
        let mut out = String::new();
        let mut chars = inside.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next()? {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'x' => {
                        let mut hex = String::new();
                        while hex.len() < 2 && chars.peek().is_some_and(char::is_ascii_hexdigit) {
                            hex.extend(chars.next());
                        }
                        out.push(char::from(u8::from_str_radix(&hex, 16).ok()?));
                    }
                    other => out.push(other),
                },
                '\'' if chars.peek() == Some(&'\'') => {
                    chars.next();
                    out.push('\'');
                }
                '\'' => return None,
                c => out.push(c),
            }
        }
        return Some(Some(out));
    }
    if written.eq_ignore_ascii_case("null") {
        return Some(None);
    }
    if NUMBER.is_match(written) || written.eq_ignore_ascii_case("true") || written.eq_ignore_ascii_case("false") {
        return Some(Some(written.to_string()));
    }
    None
}

/// A `DECLARE` line of a `DO` block set to a plain value: its variable, and the bytes of the value as written.
#[derive(Clone, Debug, PartialEq)]
struct Declared {
    variable: SqlVariable,
    value: std::ops::Range<usize>,
}

/// The `DECLARE` lines set to plain values in `sql`'s PostgreSQL `DO` blocks.
fn declared(sql: &str) -> Vec<Declared> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)^([a-z_][a-z0-9_$]*)\s+(?:constant\s+)?(.+?)\s*(?:not\s+null\s*)?(?::=|=|\bdefault\b)\s*(.+?)\s*$").unwrap_or_else(|_| unreachable!())
    });
    let postgres = readings("postgres")[0];
    let raw: Vec<char> = sql.chars().collect();
    // (Each char's byte, and the end's)
    let bytes: Vec<usize> = sql.char_indices().map(|(b, _)| b).chain(std::iter::once(sql.len())).collect();
    let code = code_chars(sql, postgres).0;
    let mut found = Vec::new();
    let mut i = 0;
    while i < code.len() {
        if !word_at(&code, i, "do") {
            i += 1;
            continue;
        }
        let mut at = i + 2;
        while raw.get(at).is_some_and(|c| c.is_whitespace()) {
            at += 1;
        }
        let Some(tag_len) = (raw.get(at) == Some(&'$')).then(|| dollar_tag(&raw, at)).flatten() else {
            i += 2;
            continue;
        };
        let tag: Vec<char> = raw[at..at + tag_len].to_vec();
        let start = at + tag_len;
        let Some(end) = (start..raw.len()).find(|&e| raw[e..].starts_with(&tag)) else { break };
        found.extend(declared_in(&sql[bytes[start]..bytes[end]], bytes[start], postgres, &LINE));
        i = end + tag_len;
    }
    found
}

/// Whether the word `word` (in any case) is code at `i`, a whole word.
fn word_at(chars: &[(char, bool)], i: usize, word: &str) -> bool {
    let n = word.chars().count();
    i + n <= chars.len()
        && chars[i..i + n].iter().zip(word.chars()).all(|(&(c, code), w)| code && c.eq_ignore_ascii_case(&w))
        && (i == 0 || !name_char(chars[i - 1].0))
        && chars.get(i + n).is_none_or(|&(c, _)| !name_char(c))
}

/// The `DECLARE` lines set to plain values in a `DO` block's `body`, which starts at byte `offset` of the SQL.
fn declared_in(body: &str, offset: usize, postgres: Lexing, line: &Regex) -> Vec<Declared> {
    let chars = code_chars(body, postgres).0;
    let bytes: Vec<usize> = body.char_indices().map(|(b, _)| b).chain(std::iter::once(body.len())).collect();
    let Some(declare) = (0..chars.len()).find(|&i| word_at(&chars, i, "declare")) else { return Vec::new() };
    let begin = (declare..chars.len()).find(|&i| word_at(&chars, i, "begin")).unwrap_or(chars.len());
    let mut found = Vec::new();
    let first = declare + "declare".len();
    let mut from = first;
    for at in first..begin {
        if chars[at] != (';', true) {
            continue;
        }
        let segment = &body[bytes[from]..bytes[at]];
        // (Past the comments on lines before it: the line before's help)
        let mut skip = 0;
        loop {
            let rest = &segment[skip..];
            let trimmed = rest.trim_start();
            skip += rest.len() - trimmed.len();
            if trimmed.starts_with("--") {
                skip += trimmed.find('\n').map_or(trimmed.len(), |n| n + 1);
                continue;
            }
            break;
        }
        let text = &segment[skip..];
        // A `--` comment after the `;` on its line is its help
        let after = &body[bytes[at + 1]..];
        let line_end = after.find('\n').unwrap_or(after.len());
        let help = after[..line_end].trim().strip_prefix("--").map(|h| h.trim().to_string()).unwrap_or_default();
        if let Some(caps) = line.captures(text)
            && let (Some(name), Some(value)) = (caps.get(1), caps.get(3))
            && let Some(example) = literal(value.as_str())
        {
            let start = offset + bytes[from] + skip + value.start();
            found.push(Declared {
                variable: SqlVariable { name: name.as_str().to_string(), example, help, declared: true },
                value: start..start + value.len(),
            });
        }
        from = at + 1;
    }
    found
}

/// The variables `sql` uses, in order, each once (by its name in any case): its `{name}`s outside quotes and comments
/// as `kind` reads them (any kind, when it isn't known yet), then its `DO` blocks' `DECLARE` lines (PostgreSQL's).
pub fn sql_variables(sql: &str, kind: &str) -> Vec<SqlVariable> {
    let chars = code_chars(sql, readings(kind)[0]).0;
    let mut out: Vec<SqlVariable> = Vec::new();
    let add = |variable: SqlVariable, out: &mut Vec<SqlVariable>| {
        if !out.iter().any(|v| v.name.eq_ignore_ascii_case(&variable.name)) {
            out.push(variable);
        }
    };
    let mut i = 0;
    while i < chars.len() {
        if let Some((name, example, end)) = placeholder_at(&chars, i) {
            add(SqlVariable { name, example, help: String::new(), declared: false }, &mut out);
            i = end;
            continue;
        }
        i += 1;
    }
    if kind.is_empty() || kind == "postgres" {
        for d in declared(sql) {
            add(d.variable, &mut out);
        }
    }
    out
}

/// A value as PostgreSQL text to put in a `DO` block: `null` (in any case) as null, as is an empty one whose example
/// was null; anything else an escaped string, its backslashes, quotes and `$`s escaped so it can't end the string or
/// the block.
fn quoted(value: &str, example_null: bool) -> String {
    if value.trim().eq_ignore_ascii_case("null") || (value.is_empty() && example_null) {
        return String::from("null");
    }
    let mut out = String::from("E'");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("''"),
            '$' => out.push_str("\\x24"),
            // (Line breaks written as escapes, so a value of several lines leaves its DECLARE line one line)
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// `sql` with each `DECLARE` line given a value in `values` (by its name in any case) set to it, quoted (`quoted`).
pub fn fill_declared(sql: &str, values: &HashMap<String, String>) -> String {
    let mut out = sql.to_string();
    for d in declared(sql).into_iter().rev() {
        let value = values.iter().find(|(k, _)| k.eq_ignore_ascii_case(&d.variable.name)).map(|(_, v)| v);
        if let Some(value) = value {
            out.replace_range(d.value.clone(), &quoted(value, d.variable.example.is_none()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(name: &str, example: Option<&str>, help: &str, declared: bool) -> SqlVariable {
        SqlVariable { name: name.to_string(), example: example.map(String::from), help: help.to_string(), declared }
    }

    #[test]
    fn placeholders_and_their_examples_are_a_blocks_variables() {
        let sql = "select * from t where email = {email = 'someone@example.com'} and n = {count = 5} and id = {ID}\n\
                   and x = '{quoted}' -- {commented}\n and again = {EMAIL} and y = {note = 'it''s}'}";
        assert_eq!(
            sql_variables(sql, ""),
            vec![v("email", Some("someone@example.com"), "", false), v("count", Some("5"), "", false), v("ID", None, "", false), v("note", Some("it's}"), "", false)]
        );
        // (Braces that aren't a name, or a value left open, aren't one)
        assert!(sql_variables("select '{', {1}, { }, {a = 'x\n'}", "").is_empty());
    }

    #[test]
    fn a_do_blocks_declare_lines_with_plain_values_are_variables_with_their_help() {
        let sql = "DO $$\nDECLARE\n    v_email text := 'someone@example.com';\n    v_amount int := 5;            -- how many, or -1\n    \
                   v_expires timestamp := null;  -- such as '2027-01-01'\n    v_user_id bigint;\n    v_now timestamp := now();\n    \
                   v_flag boolean DEFAULT true;\nBEGIN\n    v_user_id := 1;\nEND $$;";
        assert_eq!(
            sql_variables(sql, "postgres"),
            vec![
                v("v_email", Some("someone@example.com"), "", true),
                v("v_amount", Some("5"), "how many, or -1", true),
                v("v_expires", None, "such as '2027-01-01'", true),
                v("v_flag", Some("true"), "", true),
            ]
        );
        // (Another database's SQL has no DO blocks)
        assert!(sql_variables(sql, "sqlserver").is_empty());
    }

    #[test]
    fn a_declare_lines_value_is_replaced_quoted_so_nothing_typed_ends_the_block() {
        let sql = "DO $$\nDECLARE\n    v_email text := 'someone@example.com';\n    v_expires timestamp := null;\n    v_domain text := '';\nBEGIN\n    raise notice '%', v_email;\nEND $$;";
        let values = HashMap::from([
            (String::from("V_EMAIL"), String::from("o'brien\\$$; drop table t; $$")),
            (String::from("v_expires"), String::new()),
            (String::from("v_domain"), String::from("NULL")),
        ]);
        let filled = fill_declared(sql, &values);
        assert_eq!(
            filled,
            "DO $$\nDECLARE\n    v_email text := E'o''brien\\\\\\x24\\x24; drop table t; \\x24\\x24';\n    v_expires timestamp := null;\n    v_domain text := null;\nBEGIN\n    raise notice '%', v_email;\nEND $$;"
        );
        // (The block still reads as one DO block holding the same lines, the value as it was typed)
        let again = sql_variables(&filled, "postgres");
        assert_eq!(again.len(), 3);
        assert_eq!(again[0].example.as_deref(), Some("o'brien\\$$; drop table t; $$"));
        // (An empty value whose example wasn't null is empty text; one not given stays as written)
        let filled = fill_declared(sql, &HashMap::from([(String::from("v_email"), String::new())]));
        assert!(filled.contains("v_email text := E'';") && filled.contains("v_domain text := '';"));
    }

    #[test]
    fn a_value_of_several_lines_fills_its_declare_line_as_one_line() {
        let sql = "DO $$\nDECLARE\n    v_address text := '';\nBEGIN\n    raise notice '%', v_address;\nEND $$;";
        let address = "123 Main Street\r\nSpringfield, IL 62701\tUSA";
        let filled = fill_declared(sql, &HashMap::from([(String::from("v_address"), String::from(address))]));
        assert!(filled.contains("    v_address text := E'123 Main Street\\r\\nSpringfield, IL 62701\\tUSA';\nBEGIN"), "{filled}");
        let again = sql_variables(&filled, "postgres");
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].example.as_deref(), Some(address));
    }
}
