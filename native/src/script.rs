//! A PowerShell script's parameters, read from its `param()` block as `app.js` reads them (`findParamBlock`,
//! `parseScriptParams`), and the command and arguments their values give, for Files' script tools.

use serde_json::{Map, Value};

/// A parameter: its name, and whether it is a `[switch]`, which takes no value.
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub switch: bool,
}

/// The inside of the script's `param(...)` block, when it starts with one (after comments and attributes).
pub(crate) fn param_block(script: &str) -> Option<&str> {
    let bytes = script.as_bytes();
    let mut at = 0;
    // Skips white space, comments (`#` lines and `<# #>` blocks) and attributes (`[CmdletBinding()]`).
    loop {
        while at < bytes.len() && (bytes[at] as char).is_whitespace() {
            at += 1;
        }
        if script[at..].starts_with("<#") {
            at += script[at..].find("#>").map(|end| end + 2)?;
        } else if script[at..].starts_with('#') {
            at += script[at..].find('\n').unwrap_or(script.len() - at);
        } else if script[at..].starts_with('[') && !script[at..].starts_with("[switch") {
            let end = script[at..].find(']')?;
            if script[at..at + end].contains('\n') {
                return None;
            }
            at += end + 1;
        } else {
            break;
        }
    }
    let rest = &script[at..];
    if !rest
        .get(..5)
        .is_some_and(|word| word.eq_ignore_ascii_case("param"))
    {
        return None;
    }
    let open = 5 + rest[5..].find(|c: char| !c.is_whitespace())?;
    if rest.as_bytes()[open] != b'(' {
        return None;
    }
    let start = open + 1;
    let mut depth = 1;
    let mut quote = None;
    let chars: Vec<(usize, char)> = rest[start..].char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (offset, c) = chars[i];
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' => {
                while i < chars.len() && chars[i].1 != '\n' {
                    i += 1;
                }
            }
            None if c == '(' => depth += 1,
            None if c == ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&rest[start..start + offset]);
                }
            }
            None => {}
        }
        i += 1;
    }
    None
}

/// The script's parameters, in order: the first variable of each, outside its attributes and default value.
pub fn params(script: &str) -> Vec<Param> {
    let Some(block) = param_block(script) else {
        return Vec::new();
    };
    let mut params: Vec<Param> = Vec::new();
    let mut depth = 0i32;
    let mut quote = None;
    let mut has_name = false;
    let mut attributes = String::new();
    let chars: Vec<char> = block.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if "([{".contains(c) {
            depth += 1;
            if !has_name {
                attributes.push(c);
            }
        } else if ")]}".contains(c) {
            depth -= 1;
            if !has_name {
                attributes.push(c);
            }
        } else if depth == 0 && c == ',' {
            has_name = false;
            attributes.clear();
        } else if depth == 0 && c == '$' && !has_name {
            let name: String = chars[i + 1..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
                .collect();
            if !name.is_empty() {
                has_name = true;
                if !params.iter().any(|param| param.name == name) {
                    let switch = attributes
                        .to_lowercase()
                        .replace(char::is_whitespace, "")
                        .contains("[switch]");
                    params.push(Param { name, switch });
                }
            }
        } else if !has_name {
            attributes.push(c);
        }
        i += 1;
    }
    params
}

/// The arguments the parameters' values give: `-Name value`, or `-Name` for a switch that's on.
pub fn args(params: &[Param], values: &Map<String, Value>) -> Vec<String> {
    let mut args = Vec::new();
    for param in params {
        match values.get(&param.name) {
            Some(Value::Bool(true)) if param.switch => args.push(format!("-{}", param.name)),
            Some(Value::String(value)) if !param.switch && !value.is_empty() => {
                args.push(format!("-{}", param.name));
                args.push(value.clone());
            }
            _ => {}
        }
    }
    args
}

/// Text quoted for PowerShell, as `'it''s'`.
fn quote(text: &str) -> String {
    taskproxy::common::powershell_quoted(text)
}

/// The command the script runs as, to read or copy: from the project's folder, or with the full path.
pub fn command(
    path: &str,
    root: &str,
    full_path: bool,
    params: &[Param],
    values: &Map<String, Value>,
) -> String {
    let root = root.replace('\\', "/").trim_end_matches('/').to_string();
    let path = if full_path && !root.is_empty() {
        format!("{root}/{path}")
    } else {
        format!("./{path}")
    };
    // (Always quoted and called: left bare when it held none of a short list, a path with `|`, `<`, `>`, `,` or `@`
    // read as a pipe, a redirect or an array, 2026-12-09)
    let mut parts = vec![format!("& {}", quote(&path))];
    for param in params {
        match values.get(&param.name) {
            Some(Value::Bool(true)) if param.switch => parts.push(format!("-{}", param.name)),
            Some(Value::String(value)) if !param.switch && !value.is_empty() => {
                parts.push(format!("-{}", param.name));
                parts.push(quote(value));
            }
            _ => {}
        }
    }
    parts.join(" ")
}

/// `command` in Proxy Terminal's own language, for a script it runs, to paste into it: as it is when it can't be
/// translated.
pub fn proxy_command(command: &str) -> String {
    match taskproxy::shell_view::to_proxy(command) {
        // (Without the line marking a file to run with PowerShell's behaviors)
        Ok(text) => text.lines().filter(|line| !line.starts_with('#')).collect::<Vec<_>>().join("\n").trim().to_string(),
        Err(_) => command.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn names(script: &str) -> Vec<(String, bool)> {
        params(script)
            .into_iter()
            .map(|param| (param.name, param.switch))
            .collect()
    }

    #[test]
    fn a_command_is_put_in_proxy_terminals_language() {
        let shown = proxy_command("& './tools/greet.ps1' -Name 'Erik' -Loud");
        assert!(shown.contains("./tools/greet.ps1") && !shown.starts_with(['&', '#']) && !shown.contains('\n'), "{shown}");
        assert_eq!(proxy_command("Get-AzVM"), "Get-AzVM");
    }

    #[test]
    fn parameters_are_read_after_comments_and_attributes_with_their_switches() {
        let script = "<#\n.SYNOPSIS\nBuilds.\n#>\n# A comment\n[CmdletBinding()]\nparam(\n    [Parameter(Mandatory)][string]$Target = 'release', # the (build) target\n    [switch]$Clean,\n    [ValidateSet('a', 'b')]\n    [string] $Mode = \"a, b\",\n    $Target\n)\nWrite-Host $Target";
        assert_eq!(
            names(script),
            vec![
                ("Target".into(), false),
                ("Clean".into(), true),
                ("Mode".into(), false)
            ]
        );
        assert!(params("Write-Host 'no params'").is_empty());
        assert!(params("Write-Host 'x'\nparam($Late)").is_empty());
        assert!(params("param(\n  $Unclosed").is_empty());
    }

    #[test]
    fn values_give_the_arguments_and_the_command_to_copy() {
        let params = params("param([string]$Name, [switch]$Force, $Empty)");
        let values = json!({ "Name": "it's here", "Force": true, "Empty": "" });
        let values = values.as_object().unwrap();
        assert_eq!(args(&params, values), vec!["-Name", "it's here", "-Force"]);
        assert_eq!(
            command("build.ps1", "/repo", false, &params, values),
            "& './build.ps1' -Name 'it''s here' -Force"
        );
        assert_eq!(
            command(
                "tools/my build.ps1",
                "C:\\Code\\repo\\",
                true,
                &params,
                &Map::new()
            ),
            "& 'C:/Code/repo/tools/my build.ps1'"
        );
    }

    /// A path holding what PowerShell reads as a pipe, a redirect, an array or a splat is still the script's path
    /// (2026-12-09: only a few such characters were quoted, and a path with `|` was copied as a pipe).
    #[test]
    fn every_path_is_quoted_and_called() {
        for path in ["a|b.ps1", "a<b.ps1", "a>b.ps1", "a,b.ps1", "@a.ps1", "a#b.ps1", "plain.ps1"] {
            assert_eq!(command(path, "/repo", false, &[], &Map::new()), format!("& './{path}'"));
        }
    }
}
