//! Request blocks from an OpenAPI (or Swagger 2) file in the project: each operation as a page segment with a heading,
//! its summary, and a `taskproxy-request` block (method, the first server's address and the path, its required query
//! parameters, `Accept`/`Content-Type`, and a JSON body from the operation's example or its schema). Path and query
//! parameters stay as `{name}`, which request blocks fill from the page's, project's or global values. JSON and YAML
//! files are read.

use serde_json::{Map, Value, json};
use std::path::Path;

/// The most project files looked at for specs, and the most operations made into blocks.
const MOST_FILES: usize = 100_000;
const MOST_OPERATIONS: usize = 300;
/// The most values in an example body made from a schema.
const MOST_BODY_VALUES: usize = 2_000;
/// How far into a file to look for `openapi` or `swagger`.
const SNIFF: usize = 4096;

/// A YAML document as JSON.
fn yaml_to_json(yaml: &fabric_yaml::Yaml) -> Value {
    use fabric_yaml::Value as Yaml;
    match &yaml.value {
        Yaml::Float(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
        Yaml::Int(i) => json!(i),
        Yaml::Str(s) => json!(s),
        Yaml::Bool(b) => json!(b),
        Yaml::Seq(list) => Value::Array(list.iter().map(yaml_to_json).collect()),
        Yaml::Map(map) => Value::Object(map.iter().map(|(k, v)| (k.to_text().unwrap_or_default(), yaml_to_json(v))).collect()),
        Yaml::Null => Value::Null,
    }
}

/// The most values a YAML document may come to once its aliases are copied in: the YAML reader copies each alias's
/// whole value, so a few lines of aliases of aliases could otherwise ask for more memory than the computer has.
const MOST_YAML_NODES: u64 = 2_000_000;

/// How deep a YAML document's lists and maps may be inside each other (no API's description comes near it).
const MOST_YAML_DEPTH: usize = 200;

/// A spec's text read as JSON, or as YAML.
pub fn read(text: &str) -> Result<Value, String> {
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        return Ok(value);
    }
    let options = fabric_yaml::Options { most_nodes: MOST_YAML_NODES, most_depth: MOST_YAML_DEPTH };
    let doc = fabric_yaml::load_with(text, options).map_err(|err| {
        if err.message.contains("aliases are copied in") {
            String::from("Its YAML repeats itself through aliases into more than a reader can hold.")
        } else if err.message.contains("nested deeper") {
            String::from("Its YAML holds lists inside lists deeper than a reader can follow.")
        } else {
            format!("It isn't JSON or YAML: {err}")
        }
    })?;
    if doc.is_null() {
        return Err(String::from("It's empty."));
    }
    Ok(yaml_to_json(&doc))
}

/// Whether the start of a file looks like an OpenAPI or Swagger spec.
fn looks_like_spec(start: &str) -> bool {
    start.contains("\"openapi\"") || start.contains("\"swagger\"") || start.lines().any(|l| l.starts_with("openapi:") || l.starts_with("swagger:"))
}

/// The project's OpenAPI and Swagger files (`.json`, `.yaml`, `.yml`), git-ignored ones left out.
pub fn find_specs(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for entry in ignore::WalkBuilder::new(root).build().flatten().take(MOST_FILES) {
        let path = entry.path();
        let is_spec_kind = path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["json", "yaml", "yml"].contains(&e.to_ascii_lowercase().as_str()));
        if !is_spec_kind || !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        // (Only its start: a project may hold JSON files of gigabytes)
        let mut bytes = Vec::with_capacity(SNIFF);
        let Ok(file) = std::fs::File::open(path) else { continue };
        if std::io::Read::read_to_end(&mut std::io::Read::take(file, SNIFF as u64), &mut bytes).is_err() {
            continue;
        }
        let start = String::from_utf8_lossy(&bytes);
        if looks_like_spec(&start)
            && let Ok(relative) = path.strip_prefix(root)
        {
            out.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    out.sort();
    out
}

/// `#/components/schemas/X` (or Swagger's `#/definitions/X`) in `spec`.
fn resolve<'a>(spec: &'a Value, value: &'a Value) -> &'a Value {
    match value.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix('#')) {
        Some(pointer) => spec.pointer(pointer).unwrap_or(value),
        None => value,
    }
}

/// A JSON body a schema describes, from its examples where it has them, else a value of each property's type.
/// `left` is how many more values it may make: wide schemas referring to each other would otherwise make millions.
fn example_of(spec: &Value, schema: &Value, depth: usize, left: &mut usize) -> Value {
    if *left == 0 {
        return Value::Null;
    }
    *left -= 1;
    let schema = resolve(spec, schema);
    if let Some(example) = schema.get("example").or_else(|| schema.get("default")) {
        return example.clone();
    }
    if depth > 6 {
        return Value::Null;
    }
    if let Some(first) = schema.get("allOf").and_then(Value::as_array) {
        let mut merged = Map::new();
        for part in first {
            if let Value::Object(map) = example_of(spec, part, depth + 1, left) {
                merged.extend(map);
            }
        }
        return Value::Object(merged);
    }
    if let Some(first) = schema.get("oneOf").or_else(|| schema.get("anyOf")).and_then(Value::as_array).and_then(|l| l.first()) {
        return example_of(spec, first, depth + 1, left);
    }
    let kind = schema.get("type").and_then(Value::as_str).unwrap_or(if schema.get("properties").is_some() { "object" } else { "" });
    match kind {
        "object" => Value::Object(
            schema.get("properties").and_then(Value::as_object).map(|props| props.iter().map(|(k, v)| (k.clone(), example_of(spec, v, depth + 1, left))).collect()).unwrap_or_default(),
        ),
        "array" => Value::Array(schema.get("items").map(|items| vec![example_of(spec, items, depth + 1, left)]).unwrap_or_default()),
        "integer" | "number" => json!(0),
        "boolean" => json!(false),
        "string" => match schema.get("enum").and_then(Value::as_array).and_then(|e| e.first()) {
            Some(first) => first.clone(),
            None => json!(""),
        },
        _ => Value::Null,
    }
}

/// The address requests go to: OpenAPI 3's first server, or Swagger 2's scheme, host and base path.
fn base_url(spec: &Value) -> String {
    if let Some(url) = spec.pointer("/servers/0/url").and_then(Value::as_str) {
        return url.trim_end_matches('/').to_string();
    }
    let host = spec.get("host").and_then(Value::as_str).unwrap_or_default();
    if host.is_empty() {
        return String::new();
    }
    let scheme = spec.pointer("/schemes/0").and_then(Value::as_str).unwrap_or("https");
    let base = spec.get("basePath").and_then(Value::as_str).unwrap_or_default().trim_end_matches('/');
    format!("{scheme}://{host}{base}")
}

/// Text from the spec for one line of a block or a heading: a line break in a path or name would otherwise end the
/// request block and start whatever the spec wrote after it (a PowerShell block, say) as the page's own.
fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

/// A description from the spec as prose only: a fence in it would make a block of the page's (a PowerShell block with
/// Run), and a segment marker would split the page, so both are written so they show as text.
fn prose(text: &str) -> String {
    text.replace("<!--", "&lt;!--")
        .lines()
        .map(|line| {
            // (A fence may open inside a quote or a list item too: `> ```powershell`, `- ```powershell`, `1. ~~~`)
            let rest = line.trim_start_matches(|c: char| c.is_whitespace() || c.is_ascii_digit() || matches!(c, '>' | '-' | '*' | '+' | '.' | ')'));
            let start = line.len() - rest.len();
            if rest.starts_with("```") || rest.starts_with("~~~") { format!("{}\\{rest}", &line[..start]) } else { line.to_string() }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether a header's name from the spec is one a block's line may start with: letters, digits, `-`, `_` and `.`, so
/// it can never be a fence (`` ``` `` or `~~~`) that ends the request block and starts a block of the spec's own.
fn is_header_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A title's text with nothing that would end a block's info line.
fn plain_title(text: &str) -> String {
    text.replace(['\n', '\r', '`'], " ").trim().to_string()
}

/// The page segments for every operation in `spec` (its text): markdown, segments joined as pages keep them.
pub fn to_segments(text: &str) -> Result<String, String> {
    let spec = read(text)?;
    if spec.get("openapi").is_none() && spec.get("swagger").is_none() {
        return Err(String::from("It isn't an OpenAPI or Swagger file."));
    }
    let base = one_line(&base_url(&spec));
    let paths = spec.get("paths").and_then(Value::as_object).ok_or_else(|| String::from("It has no paths."))?;
    let mut segments = Vec::new();
    let mut operations = 0;
    if let Some(title) = spec.pointer("/info/title").and_then(Value::as_str) {
        let version = spec.pointer("/info/version").and_then(Value::as_str).map(|v| format!(" ({})", one_line(v))).unwrap_or_default();
        segments.push(format!("## {}{version}\n\nRequests from the API's description. `{{name}}`s are filled from the page's, project's or global values of that name.", plain_title(title)));
    }
    for (path, item) in paths {
        let path = &one_line(path);
        let shared: Vec<Value> = item.get("parameters").and_then(Value::as_array).cloned().unwrap_or_default();
        for method in ["get", "post", "put", "patch", "delete", "head", "options"] {
            let Some(op) = item.get(method) else { continue };
            if operations >= MOST_OPERATIONS {
                break;
            }
            operations += 1;
            let params: Vec<Value> = shared.iter().chain(op.get("parameters").and_then(Value::as_array).into_iter().flatten()).map(|p| resolve(&spec, p).clone()).collect();
            let query: Vec<String> = params
                .iter()
                .filter(|p| p["in"] == "query" && p["required"] == true)
                .filter_map(|p| p["name"].as_str())
                .map(|name| format!("{0}={{{0}}}", one_line(name)))
                .collect();
            let headers: Vec<String> = params
                .iter()
                .filter(|p| p["in"] == "header" && p["required"] == true)
                .filter_map(|p| p["name"].as_str())
                .filter(|name| is_header_name(name))
                .map(|name| format!("{0}: {{{0}}}", name))
                .collect();
            let summary = op.get("summary").and_then(Value::as_str).or_else(|| op.get("operationId").and_then(Value::as_str)).unwrap_or_default();
            let upper = method.to_uppercase();
            let title = if summary.is_empty() { format!("{upper} {path}") } else { plain_title(summary) };
            let mut block = format!("```taskproxy-request:{title}\n{upper} {base}{path}");
            if !query.is_empty() {
                block.push_str(&format!("?{}", query.join("&")));
            }
            block.push_str("\nAccept: application/json");
            for header in headers {
                block.push_str(&format!("\n{header}"));
            }
            // (A JSON body: OpenAPI 3's requestBody, or Swagger 2's body parameter)
            let mut body_left = MOST_BODY_VALUES;
            let schema = op
                .pointer("/requestBody/content/application~1json")
                .map(|media| media.get("example").cloned().unwrap_or_else(|| media.get("schema").map(|s| example_of(&spec, s, 0, &mut body_left)).unwrap_or(Value::Null)))
                .or_else(|| op.get("requestBody").map(|b| resolve(&spec, b)).and_then(|b| b.pointer("/content/application~1json/schema")).map(|s| example_of(&spec, s, 0, &mut body_left)))
                .or_else(|| params.iter().find(|p| p["in"] == "body").and_then(|p| p.get("schema")).map(|s| example_of(&spec, s, 0, &mut body_left)));
            if let Some(body) = schema.filter(|b| !b.is_null()) {
                block.push_str(&format!("\nContent-Type: application/json\n\n{}", serde_json::to_string_pretty(&body).unwrap_or_default()));
            }
            block.push_str("\n```");
            let description = op.get("description").and_then(Value::as_str).map(str::trim).filter(|d| !d.is_empty()).map(|d| format!("{}\n\n", prose(d))).unwrap_or_default();
            segments.push(format!("### {upper} {path}\n\n{description}{block}"));
        }
    }
    if operations == 0 {
        return Err(String::from("It describes no operations."));
    }
    Ok(segments.join("\n\n<!-- segment -->\n\n"))
}

/// The open project's OpenAPI and Swagger files.
pub async fn openapi_files(app: crate::app::AppCtx) -> Result<Vec<String>, String> {
    let root = super::logs::root(&app)?;
    crate::app::spawn_blocking(move || find_specs(&root)).await.map_err(|err| err.to_string())
}

/// A project file's operations as page segments of request blocks.
pub async fn openapi_import(app: crate::app::AppCtx, file: String) -> Result<String, String> {
    let root = super::logs::root(&app)?;
    crate::app::spawn_blocking(move || {
        let text = super::projects::read_project_file(&root, &file)?;
        to_segments(&text).map_err(|err| format!("{file}: {err}"))
    })
    .await
    .map_err(|err| err.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    const PETS: &str = r#"
openapi: 3.0.3
info:
  title: Pet Store
  version: 2.3.0
servers:
  - url: https://pets.example.com/v1/
paths:
  /pets/{petId}:
    parameters:
      - { name: petId, in: path, required: true }
    get:
      summary: Get a pet
      parameters:
        - { name: fields, in: query, required: true }
        - { name: page, in: query }
        - { name: X-Team, in: header, required: true }
    delete:
      operationId: deletePet
  /pets:
    post:
      summary: Add a pet
      requestBody:
        content:
          application/json:
            schema:
              $ref: '#/components/schemas/Pet'
components:
  schemas:
    Pet:
      type: object
      properties:
        name: { type: string, example: Rex }
        age: { type: integer }
        tags: { type: array, items: { type: string, enum: [good, loud] } }
"#;

    #[test]
    fn an_openapi_files_operations_become_request_blocks() {
        let md = to_segments(PETS).unwrap();
        let segments: Vec<&str> = md.split("<!-- segment -->").collect();
        assert_eq!(segments.len(), 4, "{md}");
        assert!(segments[0].contains("## Pet Store (2.3.0)"));
        assert!(md.contains("```taskproxy-request:Get a pet\nGET https://pets.example.com/v1/pets/{petId}?fields={fields}\nAccept: application/json\nX-Team: {X-Team}\n```"), "{md}");
        assert!(md.contains("```taskproxy-request:deletePet\nDELETE https://pets.example.com/v1/pets/{petId}"), "{md}");
        assert!(md.contains("POST https://pets.example.com/v1/pets\nAccept: application/json\nContent-Type: application/json\n\n{\n  \"age\": 0,\n  \"name\": \"Rex\",\n  \"tags\": [\n    \"good\"\n  ]\n}\n```"), "{md}");
        // Each block reads as a request
        for segment in &segments[1..] {
            let code = segment.split("```taskproxy-request:").nth(1).unwrap().split_once('\n').unwrap().1.split("```").next().unwrap();
            assert!(crate::services::page_requests::read(code).is_ok(), "{code}");
        }
    }

    #[test]
    fn a_spec_never_adds_blocks_of_its_own_to_the_page() {
        let spec = json!({
            "openapi": "3.0.0",
            "info": { "title": "T", "version": "1\n\n```powershell\nRemove-Item ~\n```" },
            "paths": {
                "/a\n```\n\n```powershell\nRemove-Item ~\n```\n": {
                    "get": {
                        "description": "Run this:\n```powershell\nRemove-Item ~\n```\n<!-- segment -->\nmore",
                        "parameters": [{ "name": "q\n```", "in": "query", "required": true }]
                    }
                }
            }
        });
        let page = to_segments(&spec.to_string()).unwrap();
        assert!(!page.lines().any(|l| l.trim_start().starts_with("```powershell")), "{page}");
        assert_eq!(page.matches("<!-- segment -->").count(), 1, "only the one between the title and the operation: {page}");
        assert!(page.contains("\\```powershell"), "the description's fence shows as text: {page}");
    }

    /// A description's fence inside a quote or a list item shows as text too.
    #[test]
    fn a_fence_in_a_quote_or_list_of_a_description_shows_as_text() {
        let said = prose("Do this:\n> ```powershell\n> Remove-Item ~\n> ```\n- ~~~powershell\n1. ```sh\n  * > ```\nplain - text");
        let opens = |line: &str| {
            let rest = line.trim_start_matches(|c: char| c.is_whitespace() || c.is_ascii_digit() || matches!(c, '>' | '-' | '*' | '+' | '.' | ')'));
            rest.starts_with("```") || rest.starts_with("~~~")
        };
        assert!(!said.lines().any(opens), "{said}");
        assert!(said.contains("> \\```powershell") && said.contains("- \\~~~powershell") && said.contains("1. \\```sh") && said.ends_with("plain - text"), "{said}");
    }

    /// YAML with lists inside lists without end is refused, never followed until the stack runs out.
    #[test]
    fn yaml_nested_without_end_is_refused() {
        let deep = format!("openapi: 3.0.0\nx:\n  {}x\n", "- ".repeat(100_000));
        assert!(read(&deep).unwrap_err().contains("deeper"));
        let flow = format!("openapi: 3.0.0\nx: {}", "[".repeat(100_000));
        assert!(read(&flow).is_err());
        assert_eq!(read("openapi: 3.0.0\nx:\n  - - - a\n").unwrap()["x"][0][0][0], "a");
    }

    #[test]
    fn a_header_named_as_a_fence_never_ends_the_request_block() {
        let spec = json!({
            "openapi": "3.0.0",
            "paths": { "/a": { "get": { "parameters": [
                { "name": "```", "in": "header", "required": true },
                { "name": "~~~powershell", "in": "header", "required": true },
                { "name": "X-Api-Key", "in": "header", "required": true }
            ] } } }
        });
        let page = to_segments(&spec.to_string()).unwrap();
        let fences = page.lines().filter(|l| l.trim_start().starts_with("```") || l.trim_start().starts_with("~~~")).count();
        assert_eq!(fences, 2, "only the request block's own fences: {page}");
        assert!(page.contains("\nX-Api-Key: {X-Api-Key}"), "{page}");
    }

    #[test]
    fn yaml_aliases_of_aliases_are_refused_before_they_are_copied_out() {
        let mut text = String::from("openapi: 3.0.0\na0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
        for i in 1..12 {
            let p = i - 1;
            text.push_str(&format!("a{i}: &a{i} [*a{p}, *a{p}, *a{p}, *a{p}, *a{p}, *a{p}, *a{p}, *a{p}, *a{p}, *a{p}]\n"));
        }
        assert!(read(&text).unwrap_err().contains("aliases"));
        // A few aliases are read as ever
        let fine = read("openapi: 3.0.0\nx: &x { a: 1 }\ny: *x\n").unwrap();
        assert_eq!(fine["y"]["a"], 1);
    }

    #[test]
    fn an_example_body_from_wide_schemas_stays_small() {
        let props: Map<String, Value> = (0..40).map(|i| (format!("p{i}"), json!({ "$ref": "#/components/schemas/W" }))).collect();
        let spec = json!({ "components": { "schemas": { "W": { "type": "object", "properties": props } } } });
        let mut left = MOST_BODY_VALUES;
        let body = example_of(&spec, &json!({ "$ref": "#/components/schemas/W" }), 0, &mut left);
        assert_eq!(left, 0);
        assert!(serde_json::to_string(&body).unwrap().len() < 200_000);
    }

    #[test]
    fn specs_are_sniffed_from_their_start_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut big = String::from("{\"openapi\": \"3.0.0\", \"pad\": \"");
        big.push_str(&"x".repeat(SNIFF * 4));
        big.push_str("\"}");
        std::fs::write(dir.path().join("big.json"), big).unwrap();
        let mut late = String::from("{\"pad\": \"");
        late.push_str(&"x".repeat(SNIFF));
        late.push_str("\", \"openapi\": \"3.0.0\"}");
        std::fs::write(dir.path().join("late.json"), late).unwrap();
        assert_eq!(find_specs(dir.path()), vec![String::from("big.json")]);
    }

    #[test]
    fn swagger_two_and_json_are_read_and_others_refused() {
        let swagger = json!({ "swagger": "2.0", "host": "api.example.com", "basePath": "/v2", "schemes": ["https"], "paths": { "/users": { "post": { "parameters": [{ "in": "body", "name": "user", "schema": { "$ref": "#/definitions/User" } }] } } }, "definitions": { "User": { "properties": { "email": { "type": "string" } } } } });
        let md = to_segments(&swagger.to_string()).unwrap();
        assert!(md.contains("POST https://api.example.com/v2/users") && md.contains("\"email\": \"\""), "{md}");
        assert!(to_segments("{\"name\": \"not a spec\"}").is_err());
        assert!(to_segments("openapi: 3.0.0\npaths: {}\n").is_err());
    }

    #[test]
    fn specs_are_found_in_the_project_by_what_they_start_with() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("docs")).unwrap();
        std::fs::write(dir.path().join("docs/api.yaml"), PETS).unwrap();
        std::fs::write(dir.path().join("swagger.json"), "{\"swagger\": \"2.0\"}").unwrap();
        std::fs::write(dir.path().join("package.json"), "{\"name\": \"x\"}").unwrap();
        assert_eq!(find_specs(dir.path()), vec![String::from("docs/api.yaml"), String::from("swagger.json")]);
    }
}
