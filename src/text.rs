//! How text is written in a message or a record.

use std::fmt::Write as _;
use std::io;

/// Text in double quotes with what cannot be seen escaped, as every message
/// quotes something a rule file or a caller wrote.
pub(crate) fn quote(text: &str) -> String {
    let mut out = String::from('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_ascii_control() => {
                let _ = write!(out, "\\x{:02x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// JSON with the characters a page would read as markup escaped, which is how
/// every reader of these records has been sent them. They occur only inside
/// strings, so replacing them wherever they are is replacing them there.
pub(crate) fn json_escapes(encoded: &str) -> String {
    let escaped = |c| match c {
        '<' => Some("\\u003c"),
        '>' => Some("\\u003e"),
        '&' => Some("\\u0026"),
        '\u{2028}' => Some("\\u2028"),
        '\u{2029}' => Some("\\u2029"),
        _ => None,
    };
    let mut out = String::with_capacity(encoded.len());
    for c in encoded.chars() {
        match escaped(c) {
            Some(text) => out.push_str(text),
            None => out.push(c),
        }
    }
    out
}

/// Every run of white space as one space, for a reason written as a paragraph.
pub(crate) fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the system said, without the number it said it with.
pub(crate) fn system(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "no such file or directory".to_owned(),
        io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
        io::ErrorKind::NotADirectory => "not a directory".to_owned(),
        io::ErrorKind::IsADirectory => "is a directory".to_owned(),
        _ => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Error, ErrorKind};

    use super::{json_escapes, quote, system};

    // COVERS FR-5.6 | edge
    #[test]
    fn quoted_text_shows_what_cannot_be_seen() {
        let text = "a\"b\\c\nd\te\rf\u{1}é";
        assert_eq!(quote(text), r#""a\"b\\c\nd\te\rf\x01é""#);
    }

    // COVERS FR-10.4 | edge
    #[test]
    fn escaped_json_still_says_the_same() {
        let text = "a<b>&\u{2028}\u{2029}";
        let encoded = json_escapes(&serde_json::to_string(text).expect("JSON"));
        assert!(encoded.is_ascii(), "{encoded}");
        let read: String = serde_json::from_str(&encoded).expect("JSON");
        assert_eq!(read, text);
    }

    // COVERS FR-4.6 | edge
    #[test]
    fn a_system_error_is_said_without_its_number() {
        for (kind, want) in [
            (ErrorKind::NotFound, "no such file or directory"),
            (ErrorKind::PermissionDenied, "permission denied"),
            (ErrorKind::NotADirectory, "not a directory"),
            (ErrorKind::IsADirectory, "is a directory"),
        ] {
            assert_eq!(system(&Error::from(kind)), want);
        }
        assert_eq!(system(&Error::other("something else")), "something else");
    }
}
