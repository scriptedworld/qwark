//! What a clause compares a word against, and which reading of the word.

use std::fmt;

use regex::Regex;

use crate::command::Word;
use crate::text::quote;

/// How a comparison is stated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// The whole word, exactly.
    Value,
    /// Anywhere within the word.
    Partial,
    /// A regular expression over the whole word.
    Pattern,
}

impl Form {
    /// The name as a rule file spells it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Value => "value",
            Self::Partial => "partial",
            Self::Pattern => "pattern",
        }
    }
}

/// Why a comparison cannot be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchError {
    /// The pattern, and what is wrong with it.
    Pattern(String, String),
    /// None of the three was stated.
    NoForm,
    /// More than one was, and which.
    ManyForms(Vec<&'static str>),
    /// An empty `partial`, which every word contains.
    Empty,
}

impl fmt::Display for MatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pattern(text, why) => {
                write!(f, "{}: pattern will not compile: {why}", quote(text))
            }
            Self::NoForm => write!(f, "clause states no match"),
            Self::ManyForms(forms) => {
                write!(f, "clause states more than one match: {}", forms.join(", "))
            }
            Self::Empty => write!(f, "partial: match is empty and would match everything"),
        }
    }
}

impl std::error::Error for MatchError {}

/// What a word is compared against.
#[derive(Debug, Clone)]
pub struct Comparison {
    form: Form,
    text: String,
    regex: Option<Regex>,
}

impl Comparison {
    /// The whole word, exactly.
    #[must_use]
    pub fn value(text: &str) -> Self {
        Self {
            form: Form::Value,
            text: text.to_owned(),
            regex: None,
        }
    }

    /// Anywhere within the word.
    ///
    /// # Errors
    ///
    /// When `text` is empty.
    pub fn partial(text: &str) -> Result<Self, MatchError> {
        if text.is_empty() {
            return Err(MatchError::Empty);
        }
        Ok(Self {
            form: Form::Partial,
            ..Self::value(text)
        })
    }

    /// A regular expression, which has to match the whole word. Matching takes
    /// time in proportion to the word whatever the expression is.
    ///
    /// # Errors
    ///
    /// When the expression is not one, or is not one in the dialect rule files
    /// are written in.
    pub fn pattern(text: &str) -> Result<Self, MatchError> {
        let wrong = |why: String| MatchError::Pattern(text.to_owned(), why);
        // Wrapped in a group, or the anchors would hold its first and last
        // branches alone.
        let whole = format!(r"\A(?:{})\z", translate(text).map_err(wrong)?);
        let regex = Regex::new(&whole).map_err(|why| wrong(why.to_string()))?;
        Ok(Self {
            form: Form::Pattern,
            regex: Some(regex),
            ..Self::value(text)
        })
    }

    /// The one comparison a clause states.
    ///
    /// # Errors
    ///
    /// When it states none or several, or one that cannot be made.
    pub fn stated(
        value: Option<&str>,
        partial: Option<&str>,
        pattern: Option<&str>,
    ) -> Result<Self, MatchError> {
        match (value, partial, pattern) {
            (None, None, None) => Err(MatchError::NoForm),
            (Some(text), None, None) => Ok(Self::value(text)),
            (None, Some(text), None) => Self::partial(text),
            (None, None, Some(text)) => Self::pattern(text),
            _ => {
                let stated = [
                    value.map(|_| Form::Value.name()),
                    partial.map(|_| Form::Partial.name()),
                    pattern.map(|_| Form::Pattern.name()),
                ];
                Err(MatchError::ManyForms(
                    stated.into_iter().flatten().collect(),
                ))
            }
        }
    }

    /// Whether a word satisfies it.
    #[must_use]
    pub fn matches(&self, word: &str) -> bool {
        match &self.regex {
            Some(regex) => regex.is_match(word),
            None if self.form == Form::Partial => word.contains(&self.text),
            None => word == self.text,
        }
    }

    /// How it was stated.
    #[must_use]
    pub const fn form(&self) -> Form {
        self.form
    }
}

/// The comparison as its author wrote it, with nothing this adds to it.
impl fmt::Display for Comparison {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// Which form of a word a clause tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Reading {
    /// What the shell will pass, quoting and escapes resolved.
    #[default]
    Interpreted,
    /// The source as written. Testing it lets `.cl\aude` past a rule about
    /// `.claude`, so it has to be asked for.
    Written,
}

impl Reading {
    /// The reading a rule file names, where there is one. No name is the
    /// default.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "" | "interpreted" => Some(Self::Interpreted),
            "written" => Some(Self::Written),
            _ => None,
        }
    }

    /// This reading of a word. One holding a substitution has no interpreted
    /// value, and there is then nothing to test.
    #[must_use]
    pub fn of(self, word: &Word) -> Option<&str> {
        match self {
            Self::Interpreted => word.value.as_deref(),
            Self::Written => Some(&word.text),
        }
    }
}

/// A pattern in the dialect rule files are written in, as this one's engine
/// spells it, or why it is not in that dialect.
///
/// Rule files were written for Go's regexp. The two agree on nearly all of it,
/// and where they do not a pattern would change meaning or stop compiling:
/// `\d`, `\w`, `\s` and `\b` are ASCII there, `[[` and `&&` in a class are
/// themselves, and a few escapes exist on one side alone.
fn translate(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    // How far into a class this is: nothing, or the characters seen in it.
    let mut class: Option<usize> = None;
    let mut open = 0_usize;
    while let Some(c) = chars.next() {
        let seen = class.map(|n| n + 1);
        match (c, class) {
            ('\\', _) => {
                let escaped = chars.next().ok_or("it ends in a backslash")?;
                out.push_str(&escape(escaped, class.is_some())?);
                class = seen;
            }
            ('[', None) => {
                out.push('[');
                if chars.next_if_eq(&'^').is_some() {
                    out.push('^');
                }
                class = Some(0);
            }
            (']', Some(n)) if n > 0 => {
                out.push(']');
                class = None;
            }
            ('[', Some(_)) if chars.peek() == Some(&':') => {
                copy_named_class(&mut chars, &mut out)?;
                class = seen;
            }
            ('[' | ']' | '&' | '~', Some(_)) => {
                out.push('\\');
                out.push(c);
                class = seen;
            }
            ('-', Some(_)) if chars.peek() == Some(&'-') => {
                return Err("`--` in a class means different things here and there".to_owned());
            }
            ('(', None) if chars.peek() == Some(&'?') => {
                open += usize::from(group(&mut chars, &mut out)?);
            }
            ('(' | ')', None) => {
                out.push(c);
                let after = if c == '(' {
                    Some(open + 1)
                } else {
                    open.checked_sub(1)
                };
                // It would close the group the anchors are put around.
                open = after.ok_or("a `)` closes nothing")?;
            }
            _ => {
                out.push(c);
                class = seen;
            }
        }
    }
    Ok(out)
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// The classes a pattern can name inside another, as `[:alpha:]`.
const NAMED: &[&str] = &[
    "alnum", "alpha", "ascii", "blank", "cntrl", "digit", "graph", "lower", "print", "punct",
    "space", "upper", "word", "xdigit",
];

/// Copies a `[:alpha:]`, whose opening bracket has been taken. One that names
/// no class is an error there and a class of its letters here, so it is refused.
fn copy_named_class(chars: &mut Chars<'_>, out: &mut String) -> Result<(), String> {
    chars.next();
    let negated = chars.next_if_eq(&'^').is_some();
    let mut name = String::new();
    while let Some(c) = chars.next_if(char::is_ascii_alphabetic) {
        name.push(c);
    }
    let closed = chars.next() == Some(':') && chars.next() == Some(']');
    if !closed || !NAMED.contains(&name.as_str()) {
        return Err("`[:` in a class names no class".to_owned());
    }
    let not = if negated { "^" } else { "" };
    out.push_str(&format!("[:{not}{name}:]"));
    Ok(())
}

/// Copies the opening of a `(?…`, allowing the flags both dialects have, and
/// says whether it is left open, as one that only sets flags is not.
fn group(chars: &mut Chars<'_>, out: &mut String) -> Result<bool, String> {
    out.push('(');
    out.extend(chars.next());
    for c in chars.by_ref() {
        out.push(c);
        match c {
            ':' | ')' | '<' => return Ok(c != ')'),
            'i' | 'm' | 's' | 'U' | '-' | 'P' => {}
            _ => break,
        }
    }
    Err("a group of a kind rule files do not have".to_owned())
}

fn escape(c: char, in_class: bool) -> Result<String, String> {
    let wrapped = |set: &str, negated: bool| match (in_class, negated) {
        (true, false) => set.to_owned(),
        (_, true) => format!("[^{set}]"),
        (false, false) => format!("[{set}]"),
    };
    let word = "0-9A-Za-z_";
    let space = r"\t\n\x0c\r ";
    Ok(match c {
        'd' | 'D' => wrapped("0-9", c == 'D'),
        'w' | 'W' => wrapped(word, c == 'W'),
        's' | 'S' => wrapped(space, c == 'S'),
        'b' | 'B' if !in_class => format!(r"(?-u:\{c})"),
        'A' | 'z' if !in_class => format!(r"\{c}"),
        'a' | 'f' | 'n' | 'r' | 't' | 'v' | 'x' | 'p' | 'P' => format!(r"\{c}"),
        '<' | '>' => c.to_string(),
        c if c.is_ascii_punctuation() => format!(r"\{c}"),
        _ => return Err(format!("`\\{c}` is not an escape rule files have")),
    })
}
