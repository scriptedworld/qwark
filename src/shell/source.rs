//! What can be said of the text itself, without the parser.
//!
//! These are the checks the parser's tree is held against. Each knows a little
//! of Bash's quoting and nothing of its grammar, so a piece the parser read
//! wrongly is caught by something that did not read it the same way.

/// Why reading stopped, and where.
#[derive(Debug, Clone)]
pub(super) struct Stop {
    /// The byte it stopped at.
    pub at: usize,
    /// What was wrong.
    pub message: String,
    /// Whether the command ends before what it began does.
    pub incomplete: bool,
}

impl Stop {
    pub fn new(at: usize, message: impl Into<String>) -> Self {
        Self {
            at,
            message: message.into(),
            incomplete: false,
        }
    }

    pub fn truncated(at: usize, message: impl Into<String>) -> Self {
        Self {
            incomplete: true,
            ..Self::new(at, message)
        }
    }
}

pub(super) type Read<T> = Result<T, Stop>;

/// Where a literal stands, which decides what may be in it unescaped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Inside {
    /// A word outside quotes.
    Word,
    /// A double-quoted run.
    Quotes,
    /// The word of a `${x:-word}`, or a pattern inside `[[ … ]]`.
    Braces,
}

/// Whether `from..to` holds only what separates words: blanks, continued lines,
/// and newlines where they are allowed.
pub(super) fn blank(text: &str, from: usize, to: usize, newlines: bool) -> bool {
    let Some(gap) = text.as_bytes().get(from..to) else {
        return false;
    };
    let mut rest = gap;
    while let Some((first, after)) = rest.split_first() {
        rest = match (first, after) {
            (b' ' | b'\t', _) => after,
            (b'\n', _) if newlines => after,
            (b'\\', [b'\n', after @ ..]) => after,
            _ => return false,
        };
    }
    true
}

/// Whether what ends at `from` and what starts at `to` are one word: nothing
/// between them, or only lines continued with no blank.
pub(super) fn joined(text: &str, from: usize, to: usize) -> bool {
    let gap = text.as_bytes().get(from..to);
    gap.is_some_and(|gap| gap.chunks(2).all(|pair| pair == b"\\\n"))
}

/// Whether a `#` at `at` begins a word, and with it a comment. A continued line
/// is no gap: after `x\`, a `#` on the next line is more of the same word.
pub(super) fn begins_word(text: &[u8], mut at: usize) -> bool {
    while let Some(line) = text[..at].strip_suffix(b"\n") {
        let slashes = line.iter().rev().take_while(|b| **b == b'\\').count();
        if slashes % 2 == 0 {
            break;
        }
        at -= 2;
    }
    let before = at.checked_sub(1).map(|i| text[i]);
    before.is_none_or(|b| b" \t\n;&|()".contains(&b))
}

/// A `$` at the end of a continued line. The shell closes the line up before it
/// looks for an expansion, so what begins the next line may be one.
pub(super) const SPLIT_DOLLAR: &str = "$\\\n";

/// The value of literal text, with continued lines closed up, or a refusal
/// where it holds anything the shell would not take literally there.
pub(super) fn literal(src: &str, from: usize, to: usize, inside: Inside) -> Read<String> {
    let text = src
        .get(from..to)
        .ok_or_else(|| Stop::new(from, "text left over"))?;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map(|(_, n)| *n);
        if text[at..].starts_with(SPLIT_DOLLAR) {
            return Err(Stop::new(from + at, "a `$` split from what it expands"));
        }
        if c == '\\' {
            chars.next();
        } else if active(c, next, inside) {
            let message = format!("`{c}` is not literal here and was not accounted for");
            return Err(Stop::new(from + at, message));
        }
    }
    Ok(text.replace("\\\n", ""))
}

fn active(c: char, next: Option<char>, inside: Inside) -> bool {
    let everywhere = match c {
        '`' | '"' => true,
        '$' => next.is_some_and(|n| opens_expansion(n, inside)),
        _ => false,
    };
    everywhere
        || match inside {
            Inside::Word => c.is_whitespace() || "|&;<>()'".contains(c),
            Inside::Quotes => false,
            Inside::Braces => c == '\'' || ("<>".contains(c) && next == Some('(')),
        }
}

fn opens_expansion(next: char, inside: Inside) -> bool {
    let quote = matches!(next, '\'' | '"') && inside != Inside::Quotes;
    quote || next.is_ascii_alphanumeric() || "_@*#?$!-({[".contains(next)
}

/// Whether a quoted run ends where it was said to: at its first closing quote.
pub(super) fn quote_ends(text: &str, escapes: bool) -> bool {
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' if escapes => {
                chars.next();
            }
            '\'' => return at + 1 == text.len(),
            _ => {}
        }
    }
    false
}

/// Whether text is a name a variable can have.
pub(super) fn is_name(text: &str) -> bool {
    let mut bytes = text.bytes();
    let first = bytes
        .next()
        .is_some_and(|b| b == b'_' || b.is_ascii_alphabetic());
    first && bytes.all(|b| b == b'_' || b.is_ascii_alphanumeric())
}

/// The bytes of the name `text` begins with: a variable's, one digit, or one of
/// the special parameters.
pub(super) fn parameter(text: &str, braced: bool) -> usize {
    let bytes = text.as_bytes();
    let run = |keep: fn(&u8) -> bool| bytes.iter().take_while(|b| keep(b)).count();
    match bytes.first() {
        Some(b) if *b == b'_' || b.is_ascii_alphabetic() => {
            run(|b| *b == b'_' || b.is_ascii_alphanumeric())
        }
        Some(b) if b.is_ascii_digit() && braced => run(u8::is_ascii_digit),
        Some(b) if b.is_ascii_digit() || b"@*#?$!-".contains(b) => 1,
        _ => 0,
    }
}

/// A cursor over shell text that knows what is open around it.
struct Scan<'a> {
    bytes: &'a [u8],
    at: usize,
    open: Vec<u8>,
}

impl Scan<'_> {
    fn peek(&self, ahead: usize) -> u8 {
        self.bytes.get(self.at + ahead).copied().unwrap_or(0)
    }

    /// Takes one step. False where something closes that was never opened.
    fn step(&mut self) -> bool {
        let (c, next) = (self.peek(0), self.peek(1));
        self.at += 1;
        match self.open.last().copied() {
            Some(b'\'') => self.close_on(c, b'\''),
            Some(b'A') if c == b'\\' => self.at += 1,
            Some(b'A') if c == b'\'' => self.drop_open(),
            Some(b'A') => {}
            Some(b'"') => self.quoted(c, next),
            top => return self.plain(top, c, next),
        }
        true
    }

    fn drop_open(&mut self) {
        self.open.pop();
    }

    fn close_on(&mut self, c: u8, closer: u8) {
        if c == closer {
            self.drop_open();
        }
    }

    fn push(&mut self, closer: u8, extra: usize) {
        self.open.push(closer);
        self.at += extra;
    }

    fn quoted(&mut self, c: u8, next: u8) {
        match (c, next) {
            (b'\\', _) => self.at += 1,
            (b'"', _) => self.drop_open(),
            (b'$', b'(') => self.push(b')', 1),
            (b'$', b'{') => self.push(b'}', 1),
            (b'`', _) => self.push(b'`', 0),
            _ => {}
        }
    }

    fn plain(&mut self, top: Option<u8>, c: u8, next: u8) -> bool {
        match (c, next) {
            (b'\\', _) => self.at += 1,
            (b'\'' | b'"', _) => self.push(c, 0),
            (b'$', b'\'') => self.push(b'A', 1),
            (b'$', b'{') => self.push(b'}', 1),
            (b'(', _) => self.push(b')', 0),
            (b'`', _) if top == Some(b'`') => self.drop_open(),
            (b'`', _) => self.push(b'`', 0),
            (b')', _) if top == Some(b')') => self.drop_open(),
            (b')', _) => return false,
            (b'}', _) if top == Some(b'}') => self.drop_open(),
            (b'#', _) if self.begins_word() => self.skip_comment(),
            _ => {}
        }
        true
    }

    fn begins_word(&self) -> bool {
        self.open.last() != Some(&b'}') && begins_word(self.bytes, self.at - 1)
    }

    fn skip_comment(&mut self) {
        while self.at < self.bytes.len() && self.peek(0) != b'\n' {
            self.at += 1;
        }
    }
}

/// The newline ending the line `from` is on, quoting and nesting allowed for.
pub(super) fn line_end(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let (at, open) = (from, Vec::new());
    let mut scan = Scan { bytes, at, open };
    while scan.at < bytes.len() {
        if scan.open.is_empty() && scan.peek(0) == b'\n' {
            return Some(scan.at);
        }
        if !scan.step() {
            // A `)` closing what surrounds this: the line goes on past it.
            scan.open.clear();
        }
    }
    None
}

/// Where the expansion starting at `from` ends, by its own brackets.
pub(super) fn expansion_end(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let open = vec![b'"'];
    let mut scan = Scan {
        bytes,
        at: from,
        open,
    };
    scan.step();
    while scan.open.len() > 1 && scan.at < bytes.len() {
        scan.step();
    }
    (scan.open.len() == 1).then_some(scan.at)
}

/// Whether a command that could not be read looks cut short, not wrong.
pub(super) fn cut_short(src: &str) -> bool {
    let bytes = src.as_bytes();
    let (at, open) = (0, Vec::new());
    let mut scan = Scan { bytes, at, open };
    while scan.at < bytes.len() {
        if !scan.step() {
            return false;
        }
    }
    let ends_joining = ["|", "&&", "|&"]
        .iter()
        .any(|op| src.trim_end().ends_with(op));
    !scan.open.is_empty() || ends_joining || unfinished_blocks(src)
}

fn unfinished_blocks(src: &str) -> bool {
    let words = src.split(|c: char| c.is_whitespace() || c == ';');
    let balance = words.map(|word| match word {
        "if" | "case" | "for" | "while" | "until" | "select" | "{" => 1,
        "fi" | "esac" | "done" | "}" => -1,
        _ => 0,
    });
    balance.sum::<i32>() > 0
}
