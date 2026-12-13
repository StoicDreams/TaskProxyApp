//! A small reader of the XML test frameworks write their results in (JUnit's, as pytest writes it, and .NET's TRX):
//! elements with their attributes and text, comments, CDATA and the usual entities. Not a full XML parser: no DTDs,
//! no namespaces beyond dropping an element's prefix.

/// An element: its name without any prefix, its attributes, and what's inside it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    /// An attribute's value (named without its prefix).
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// The elements directly inside it.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    /// The first element directly inside it named `name`.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    /// Every element named `name`, it and everything inside it, in document order.
    pub fn descendants<'a>(&'a self, name: &'a str, out: &mut Vec<&'a Element>) {
        if self.name == name {
            out.push(self);
        }
        for e in self.elements() {
            e.descendants(name, out);
        }
    }

    /// All the text inside it, its elements' included.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for node in &self.children {
            match node {
                Node::Text(t) => out.push_str(t),
                Node::Element(e) => out.push_str(&e.text()),
            }
        }
        out
    }
}

/// The name without its prefix (`t:UnitTest` is `UnitTest`).
fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_string()
}

/// The longest an entity is between its `&` and its `;` (`#x10FFFF`).
const MOST_ENTITY: usize = 10;
/// How deep elements may be inside each other: reports and project files are a few deep, and one made thousands deep
/// would run out of stack when it's read through or dropped.
const MOST_DEPTH: usize = 200;

/// `text` with its entities read.
pub fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        // (An entity's `;` is looked for only as far as one can be: looking to the text's end at each `&` took time by
        // the text's length squared)
        let Some(end) = rest.as_bytes().iter().take(MOST_ENTITY + 1).position(|b| *b == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let read = match entity {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match read {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Reads `text` as XML: its root element, or why it can't be read.
pub fn parse(text: &str) -> Result<Element, String> {
    let mut stack: Vec<Element> = vec![Element::default()];
    let mut rest = text.trim_start_matches('\u{feff}');
    while !rest.is_empty() {
        let Some(open) = rest.find('<') else {
            push_text(&mut stack, rest);
            break;
        };
        push_text(&mut stack, &rest[..open]);
        rest = &rest[open..];
        if let Some(after) = rest.strip_prefix("<!--") {
            let end = after.find("-->").ok_or("A comment isn't closed.")?;
            rest = &after[end + 3..];
        } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let end = after.find("]]>").ok_or("A CDATA section isn't closed.")?;
            if let Some(Node::Text(t)) = stack.last_mut().and_then(|e| e.children.last_mut()) {
                t.push_str(&after[..end]);
            } else if let Some(top) = stack.last_mut() {
                top.children.push(Node::Text(after[..end].to_string()));
            }
            rest = &after[end + 3..];
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            let end = rest.find('>').ok_or("A declaration isn't closed.")?;
            rest = &rest[end + 1..];
        } else if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>').ok_or("A closing tag isn't closed.")?;
            let name = local(after[..end].trim());
            rest = &after[end + 1..];
            if stack.len() < 2 {
                return Err(format!("</{name}> closes nothing."));
            }
            let done = stack.pop().unwrap_or_default();
            if done.name != name {
                return Err(format!("<{}> is closed by </{name}>.", done.name));
            }
            if let Some(top) = stack.last_mut() {
                top.children.push(Node::Element(done));
            }
        } else {
            let (element, closed, used) = read_tag(&rest[1..])?;
            rest = &rest[1 + used..];
            if closed {
                if let Some(top) = stack.last_mut() {
                    top.children.push(Node::Element(element));
                }
            } else {
                if stack.len() > MOST_DEPTH {
                    return Err(format!("<{}> is more than {MOST_DEPTH} elements deep.", element.name));
                }
                stack.push(element);
            }
        }
    }
    if stack.len() != 1 {
        return Err(format!("<{}> isn't closed.", stack.last().map(|e| e.name.as_str()).unwrap_or_default()));
    }
    let top = stack.pop().unwrap_or_default();
    top.children
        .into_iter()
        .find_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
        .ok_or_else(|| String::from("There's no element."))
}

fn push_text(stack: &mut [Element], text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(top) = stack.last_mut() {
        let text = unescape(text);
        match top.children.last_mut() {
            Some(Node::Text(t)) => t.push_str(&text),
            _ => top.children.push(Node::Text(text)),
        }
    }
}

/// An opening tag after its `<`: the element, whether it closed itself (`/>`), and how much of `text` it took.
fn read_tag(text: &str) -> Result<(Element, bool, usize), String> {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() && !bytes[at].is_ascii_whitespace() && bytes[at] != b'>' && bytes[at] != b'/' {
        at += 1;
    }
    let mut element = Element { name: local(&text[..at]), ..Default::default() };
    if element.name.is_empty() {
        return Err(String::from("A tag has no name."));
    }
    loop {
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        match bytes.get(at) {
            None => return Err(format!("<{}> isn't closed.", element.name)),
            Some(b'>') => return Ok((element, false, at + 1)),
            Some(b'/') if bytes.get(at + 1) == Some(&b'>') => return Ok((element, true, at + 2)),
            Some(_) => {
                let start = at;
                while at < bytes.len() && bytes[at] != b'=' && !bytes[at].is_ascii_whitespace() && bytes[at] != b'>' && bytes[at] != b'/' {
                    at += 1;
                }
                // (A `/` that isn't the tag's end is no attribute's name: read as one, the same place was read for ever)
                if at == start {
                    return Err(format!("<{}> has a stray character among its attributes.", element.name));
                }
                let name = local(&text[start..at]);
                while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                    at += 1;
                }
                if bytes.get(at) != Some(&b'=') {
                    // (An attribute with no value)
                    element.attrs.push((name, String::new()));
                    continue;
                }
                at += 1;
                while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                    at += 1;
                }
                let quote = *bytes.get(at).ok_or("An attribute has no value.")?;
                if quote != b'"' && quote != b'\'' {
                    return Err(format!("{name}'s value isn't quoted."));
                }
                let end = text[at + 1..].find(quote as char).ok_or("An attribute's value isn't closed.")?;
                element.attrs.push((name, unescape(&text[at + 1..at + 1 + end])));
                at += end + 2;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_attributes_and_text_are_read_with_their_entities() {
        let root = parse(r#"<?xml version="1.0" encoding="utf-8"?>
<!-- results -->
<testsuites><testsuite name="pytest" tests='2'>
  <testcase classname="tests.test_a" name="test_one" time="0.01"/>
  <testcase classname="tests.test_a" name="test_two"><failure message="assert 1 &gt; 2">a &amp; b<![CDATA[ <raw> ]]>&#x41;&#66;</failure></testcase>
</testsuite></testsuites>"#)
        .unwrap();
        assert_eq!(root.name, "testsuites");
        let mut cases = Vec::new();
        root.descendants("testcase", &mut cases);
        assert_eq!(cases.len(), 2);
        assert_eq!(cases[0].attr("name"), Some("test_one"));
        let failure = cases[1].child("failure").unwrap();
        assert_eq!(failure.attr("message"), Some("assert 1 > 2"));
        assert_eq!(failure.text(), "a & b <raw> AB");
    }

    #[test]
    fn prefixes_are_dropped_and_mistakes_are_said() {
        let root = parse(r#"<t:TestRun xmlns:t="x"><t:Results/></t:TestRun>"#).unwrap();
        assert_eq!((root.name.as_str(), root.child("Results").is_some()), ("TestRun", true));
        assert!(parse("<a><b></a>").unwrap_err().contains("closed by"));
        assert!(parse("<a>").unwrap_err().contains("isn't closed"));
        assert!(parse("just text").is_err());
        assert_eq!(unescape("a &unknown; & b"), "a &unknown; & b");
    }

    /// A `/` among a tag's attributes that isn't its end (`<a / >`, as a project file from anywhere can hold) is a
    /// mistake said, never read for ever as an attribute with no name.
    #[test]
    fn a_stray_slash_in_a_tag_is_a_mistake_not_read_for_ever() {
        for text in ["<a / >", "<a /b>", "<Project Sdk=\"x\" / ><a/></Project>", "<a =>"] {
            assert!(parse(text).is_err(), "{text}");
        }
        // (A tag's own end, and an attribute with no value, are still read)
        let root = parse("<a b c='1' />").unwrap();
        assert_eq!(root.attrs, vec![(String::from("b"), String::new()), (String::from("c"), String::from("1"))]);
    }

    /// Elements thousands deep are refused, rather than running out of stack when the tree is read through or dropped.
    #[test]
    fn elements_too_deep_are_refused() {
        let deep = format!("{}{}", "<a>".repeat(100_000), "</a>".repeat(100_000));
        assert!(parse(&deep).unwrap_err().contains("deep"));
        let fine = format!("{}<b/>{}", "<a>".repeat(50), "</a>".repeat(50));
        let root = parse(&fine).unwrap();
        let mut found = Vec::new();
        root.descendants("b", &mut found);
        assert_eq!(found.len(), 1);
    }

    /// Text of many `&` with no entity's end is read in one pass (each `&` once looked to the text's end for a `;`).
    #[test]
    fn many_ampersands_without_an_entity_are_read_in_one_pass() {
        let text = "&".repeat(1_000_000);
        assert_eq!(unescape(&text), text);
        assert_eq!(unescape("&#x10FFFF;&amp;&toolongtobeanentity;"), "\u{10FFFF}&&toolongtobeanentity;");
    }
}
