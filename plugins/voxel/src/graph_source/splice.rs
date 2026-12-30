//! Adding to a graph's own text for the editor's tools, so what somebody
//! wrote stays where it was.

use super::{place, read};
use blockloom_plugin_sdk::serde_json::{self, Value};

/// The line break and blanks an entry whose value starts at `at` begins its
/// line with, or `None` when others share the line before it.
fn indent_of(text: &str, at: usize) -> Option<&str> {
    let line = text[..at].rfind('\n')?;
    let head = text[line..at].trim_start();
    // A list's item starts its line itself, an object's after its key.
    let alone = head.is_empty()
        || head
            .trim_end()
            .strip_suffix(':')
            .is_some_and(|key| serde_json::from_str::<String>(key.trim_end()).is_ok());
    alone.then(|| &text[line..at - head.len()])
}

/// `text` with `entry` added to the end of the list or object at `pointer`,
/// laid out like its neighbours. Nothing already there moves.
fn append(text: &str, pointer: &str, entry: &str) -> Result<String, String> {
    let source = read(text)?;
    let span = *source
        .spans
        .get(pointer)
        .ok_or_else(|| format!("{} is not in this graph", place(pointer)))?;
    let children: Vec<(usize, usize)> = source
        .spans
        .iter()
        .filter(|(p, _)| {
            p.strip_prefix(pointer)
                .and_then(|rest| rest.strip_prefix('/'))
                .is_some_and(|rest| !rest.contains('/'))
        })
        .map(|(_, s)| (s.start, s.end))
        .collect();
    let (at, insert) = match children.iter().max() {
        Some(&(start, end)) => match indent_of(text, start) {
            Some(indent) => (end, format!(",{indent}{entry}")),
            None => (end, format!(", {entry}")),
        },
        None => (span.start + 1, entry.to_string()),
    };
    let out = format!("{}{insert}{}", &text[..at], &text[at..]);
    read(&out)?;
    Ok(out)
}

/// `text` with `item`, written as JSON, added to the end of the list at
/// `pointer`.
pub fn append_item(text: &str, pointer: &str, item: &str) -> Result<String, String> {
    if !read(text)?
        .value
        .pointer(pointer)
        .is_some_and(Value::is_array)
    {
        return Err(format!("{} is not a list in this graph", place(pointer)));
    }
    append(text, pointer, item)
}

/// `text` with a new member `key`, its value written as JSON, on the object
/// at `pointer`. A key that is already there is refused.
pub fn append_member(text: &str, pointer: &str, key: &str, value: &str) -> Result<String, String> {
    match read(text)?.value.pointer(pointer) {
        Some(Value::Object(map)) if !map.contains_key(key) => {}
        Some(Value::Object(_)) => {
            return Err(format!("{} already has {key}", place(pointer)));
        }
        _ => return Err(format!("{} is not an object in this graph", place(pointer))),
    }
    append(text, pointer, &format!("{}: {value}", Value::from(key)))
}

/// `text` with `before` and `after` put around the value at `pointer`,
/// whose own bytes stay as they are.
pub fn wrap(text: &str, pointer: &str, before: &str, after: &str) -> Result<String, String> {
    let source = read(text)?;
    let span = source
        .spans
        .get(pointer)
        .ok_or_else(|| format!("{} is not in this graph", place(pointer)))?;
    let out = format!(
        "{}{before}{}{after}{}",
        &text[..span.start],
        &text[span.start..span.end],
        &text[span.end..]
    );
    read(&out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{append_item, append_member, wrap};

    #[test]
    fn new_entries_leave_every_old_byte_where_it_was() {
        let text = "{\n  \"a\": [\n    {\"x\": 1},\n    {\"x\": 2.0} ],\n  \"b\": [1, 2], \"c\": [],\n  \"d\": {}\n}\n";
        assert_eq!(
            append_item(text, "/a", "{\"x\": 3}").unwrap(),
            text.replace("2.0}", "2.0},\n    {\"x\": 3}")
        );
        assert_eq!(
            append_item(text, "/b", "3").unwrap(),
            text.replace("[1, 2]", "[1, 2, 3]")
        );
        assert_eq!(
            append_item(text, "/c", "9").unwrap(),
            text.replace("[]", "[9]")
        );
        assert_eq!(
            append_member(text, "/d", "k", "true").unwrap(),
            text.replace("{}", "{\"k\": true}")
        );
        assert_eq!(
            append_member(text, "", "e", "5").unwrap(),
            text.replace("{}", "{},\n  \"e\": 5")
        );
        assert_eq!(
            append_member(text, "/a/0", "y", "[4]").unwrap(),
            text.replace("\"x\": 1", "\"x\": 1, \"y\": [4]")
        );
        assert_eq!(
            wrap(text, "/a/1/x", "{\"parameter\": ", "}").unwrap(),
            text.replace("2.0", "{\"parameter\": 2.0}")
        );
        assert!(
            append_member(text, "/a/0", "x", "1")
                .unwrap_err()
                .contains("already has x")
        );
        assert!(
            append_item(text, "/d", "1")
                .unwrap_err()
                .contains("not a list")
        );
        assert!(append_item(text, "/b", "}").is_err());
        assert!(wrap(text, "/nowhere", "", "").is_err());
    }
}
