//! What stands inside a word: quoting, expansions, arithmetic and tests.
//!
//! An expansion can hold a command anywhere in it, so every one is followed to
//! the bottom and the text between is held to be literal, never assumed so.

use super::build::{Build, children, file, unmodelled};
use super::node::{Kind, Node};
use super::settle::Ts;
use super::simple::redirections_alone;
use super::source::{
    Inside, Read, SPLIT_DOLLAR, Stop, expansion_end, literal, parameter, quote_ends,
};

/// The kinds of node that are not literal text inside a word.
const EXPANDS: &[&str] = &[
    "simple_expansion",
    "expansion",
    "command_substitution",
    "process_substitution",
    "arithmetic_expansion",
    "string",
    "raw_string",
    "ansi_c_string",
    "translated_string",
];

/// The operators of `${x…}` that take a word, longest first.
const WORD_OPERATORS: &[&str] = &[
    ":-", ":=", ":+", ":?", "##", "%%", "^^", ",,", "-", "=", "+", "?", "#", "%", "^", ",", "@",
];

/// What `[[ … ]]` compares two words with.
const TEST_COMPARISONS: &[&str] = &[
    "=", "==", "!=", "=~", "<", ">", "-eq", "-ne", "-lt", "-le", "-gt", "-ge", "-nt", "-ot", "-ef",
];

/// What `[[ … ]]` asks of one word.
const TEST_QUESTIONS: &[&str] = &[
    "-a", "-b", "-c", "-d", "-e", "-f", "-g", "-h", "-k", "-n", "-o", "-p", "-r", "-s", "-t", "-u",
    "-v", "-w", "-x", "-z", "-G", "-L", "-N", "-O", "-R", "-S",
];

impl Build<'_> {
    /// Where a node is, without the blanks before it. Inside quotes the
    /// parser gives an expansion the blanks that stand in front of it.
    fn span(&self, node: Ts<'_>) -> (usize, usize) {
        let text = &self.settled.src[node.byte_range()];
        let blanks = text.len() - text.trim_start_matches([' ', '\t', '\n']).len();
        (node.start_byte() + blanks, node.end_byte())
    }

    /// The parts a node contributes to the word it is in.
    pub fn parts(&mut self, node: Ts<'_>) -> Read<Vec<Node>> {
        let (start, end) = self.span(node);
        match node.kind() {
            "concatenation" => {
                let mut parts = Vec::new();
                for child in children(node) {
                    parts.extend(self.parts(child)?);
                }
                Ok(parts)
            }
            "simple_expansion" => self.short_parameter(start, end),
            "expansion" => Ok(vec![self.parameter(node)?]),
            "command_substitution" => Ok(vec![self.substitution(node)?]),
            "process_substitution" => {
                let inside = children(node);
                let inside = self.list(&inside[1..inside.len() - 1])?;
                Ok(vec![Node::new(Kind::ProcSubst, start, end).with(inside)])
            }
            "arithmetic_expansion" => {
                let inside = children(node);
                let sum = self.arithmetic_list(&inside[1..inside.len() - 1], node)?;
                Ok(vec![Node::new(Kind::ArithmExp, start, end).with(vec![sum])])
            }
            "string" => Ok(vec![self.double_quoted(node)?]),
            "translated_string" => {
                let inside = node.child(1).map_or_else(|| unmodelled(node), Ok)?;
                let mut quoted = self.double_quoted(inside)?;
                quoted.start = start;
                quoted.marks.dollar = true;
                Ok(vec![quoted])
            }
            "raw_string" | "ansi_c_string" => Ok(vec![self.single_quoted(node)?]),
            // A dollar the grammar gave up on. What it begins is settled when
            // the word it is in is put together.
            "$" => Ok(vec![Node::new(Kind::Lit, start, end).text("$")]),
            "word" | "number" | "test_operator" | "variable_name" | "brace_expression" | "=="
            | "=~" | "declare" | "typeset" | "export" | "readonly" | "local" | "unset"
            | "unsetenv" => Ok(vec![self.lit(start, end)?]),
            // What follows `==` in a command, taken for a pattern. It is a word
            // there like any other, and is held to be one.
            "regex" => Ok(vec![self.lit(start, end)?]),
            _ => unmodelled(node),
        }
    }

    fn single_quoted(&self, node: Ts<'_>) -> Read<Node> {
        let (start, end) = (node.start_byte(), node.end_byte());
        let dollar = node.kind() == "ansi_c_string";
        let open = if dollar { start + 2 } else { start + 1 };
        let inside = self.settled.src.get(open..end).unwrap_or_default();
        if !quote_ends(inside, dollar) {
            return Err(Stop::new(
                start,
                "a quoted run that ends before it was said to",
            ));
        }
        let value = &inside[..inside.len() - 1];
        let mut quoted = Node::new(Kind::SglQuoted, start, end).text(value);
        quoted.marks.dollar = dollar;
        Ok(quoted)
    }

    fn double_quoted(&mut self, node: Ts<'_>) -> Read<Node> {
        let (start, end) = (node.start_byte(), node.end_byte());
        let text = &self.settled.src[start..end];
        if text.len() < 2 || !text.starts_with('"') || !text.ends_with('"') {
            return Err(Stop::new(start, "a quoted run with no end"));
        }
        let parts = self.between(node, start + 1, end - 1, Inside::Quotes)?;
        Ok(Node::new(Kind::DblQuoted, start, end).with(parts))
    }

    /// The parts of `from..to`: the expansions the parser found in it, and
    /// the text between them, which has to be literal.
    fn between(&mut self, node: Ts<'_>, from: usize, to: usize, inside: Inside) -> Read<Vec<Node>> {
        let mut found = Vec::new();
        expansions_in(node, from, to, &mut found);
        let mut parts = Vec::new();
        let mut at = from;
        for expansion in found {
            let raw = matches!(expansion.kind(), "raw_string" | "ansi_c_string");
            let text = &self.settled.src[expansion.byte_range()];
            if raw && text[1..].contains(['$', '`']) && inside == Inside::Braces {
                // Inside double quotes a single quote quotes nothing, so this
                // may be expanded whatever the parser made of it.
                let message = "a quote inside an expansion that may not quote";
                return Err(Stop::new(expansion.start_byte(), message));
            }
            for part in self.parts(expansion)? {
                self.gap(at, part.start, inside, &mut parts)?;
                at = part.end;
                parts.push(part);
            }
        }
        self.gap(at, to, inside, &mut parts)?;
        Ok(parts)
    }

    fn gap(&self, from: usize, to: usize, inside: Inside, into: &mut Vec<Node>) -> Read<()> {
        if from < to {
            let value = literal(self.settled.src, from, to, inside)?;
            into.push(Node::new(Kind::Lit, from, to).text(&value));
        }
        Ok(())
    }

    /// `$x`, and whatever literal text the parser took as part of the name.
    pub fn short_parameter(&self, start: usize, end: usize) -> Read<Vec<Node>> {
        let name = &self.settled.src[start + 1..end];
        let length = parameter(name, false);
        if length == 0 {
            return Err(Stop::new(start, "a `$` before nothing that has a value"));
        }
        let stop = start + 1 + length;
        let param = Node::new(Kind::Lit, start + 1, stop).text(&name[..length]);
        let expansion = Node::new(Kind::ParamExp, start, stop).named(&name[..length]);
        let mut parts = vec![expansion.with(vec![param])];
        if stop < end {
            parts.push(self.lit(stop, end)?);
        }
        Ok(parts)
    }

    /// `${x…}`. The name and the operator are read from the text, since the
    /// parser gives several shapes to one meaning.
    fn parameter(&mut self, node: Ts<'_>) -> Read<Node> {
        let (start, end) = self.span(node);
        let close = end - 1;
        let src = self.settled.src;
        let text = &src[start..close];
        let mut at = start + 2;
        let marked = text[2..].starts_with(['!', '#']) && parameter(&text[3..], true) > 0;
        if marked {
            at += 1;
        }
        let length = parameter(&src[at..close], true);
        if length == 0 || !text.starts_with("${") {
            return Err(Stop::new(
                start,
                "an expansion of something that is not a parameter",
            ));
        }
        let name = &src[at..at + length];
        let mut expansion = Node::new(Kind::ParamExp, start, close + 1).named(name);
        let param = Node::new(Kind::Lit, at, at + length).text(name);
        expansion.children.push(param);
        at += length;

        if src[at..close].starts_with('[') {
            let subscript = children(node).into_iter().find(|c| c.kind() == "subscript");
            let Some(subscript) = subscript else {
                return Err(Stop::new(at, "an index the parser did not see"));
            };
            expansion.children.push(self.index(subscript)?);
            at = subscript.end_byte();
        }
        let names = marked && matches!(&src[at..close], "*" | "@");
        if at < close && !names {
            expansion.children.extend(self.operation(node, at, close)?);
        }
        Ok(expansion)
    }

    /// What follows the parameter's name: an operator and the words it takes.
    fn operation(&mut self, node: Ts<'_>, at: usize, close: usize) -> Read<Vec<Node>> {
        let rest = &self.settled.src[at..close];
        if let Some(op) = WORD_OPERATORS.iter().find(|op| rest.starts_with(**op)) {
            let word = self.braced_word(node, at + op.len(), close)?;
            return Ok(word.into_iter().collect());
        }
        let (separator, skip) = match rest.as_bytes() {
            [b'/', b'/', ..] => (b'/', 2),
            [b'/', ..] => (b'/', 1),
            [b':', ..] => (b':', 1),
            _ => return Err(Stop::new(at, "an expansion operator that is not modelled")),
        };
        let from = at + skip;
        let mut words = Vec::new();
        let middle = self.separator(node, from, close, separator);
        words.extend(self.braced_word(node, from, middle.unwrap_or(close))?);
        if let Some(middle) = middle {
            words.extend(self.braced_word(node, middle + 1, close)?);
        }
        Ok(words)
    }

    /// The first unescaped separator outside any nested expansion.
    fn separator(&self, node: Ts<'_>, from: usize, to: usize, separator: u8) -> Option<usize> {
        let mut nested = Vec::new();
        expansions_in(node, from, to, &mut nested);
        let bytes = self.settled.src.as_bytes();
        let mut at = from;
        while at < to {
            if let Some(expansion) = nested.iter().find(|n| n.byte_range().contains(&at)) {
                at = expansion.end_byte();
            } else if bytes[at] == b'\\' {
                at += 2;
            } else if bytes[at] == separator {
                return Some(at);
            } else {
                at += 1;
            }
        }
        None
    }

    fn braced_word(&mut self, node: Ts<'_>, from: usize, to: usize) -> Read<Option<Node>> {
        let parts = self.between(node, from, to, Inside::Braces)?;
        let word = Node::new(Kind::Word, from, to).with(parts);
        Ok((from < to).then_some(word))
    }

    /// The index of `name[index]`, as a word.
    pub fn index(&mut self, subscript: Ts<'_>) -> Read<Node> {
        let text = &self.settled.src[subscript.byte_range()];
        let open = text.find('[').filter(|_| text.ends_with(']'));
        let Some(open) = open else {
            return Err(Stop::new(subscript.start_byte(), "an index with no end"));
        };
        let (from, to) = (subscript.start_byte() + open + 1, subscript.end_byte() - 1);
        let word = self.braced_word(subscript, from, to)?;
        let word = word.ok_or_else(|| Stop::new(from, "an empty index"))?;
        let literal = word.children.iter().filter(|p| p.kind == Kind::Lit);
        let (mut opened, mut closed) = (0, 0);
        for part in literal {
            opened += part.value.matches('[').count();
            closed += part.value.matches(']').count();
        }
        if opened != closed {
            return Err(Stop::new(from, "an index whose brackets do not pair"));
        }
        Ok(word)
    }

    fn substitution(&mut self, node: Ts<'_>) -> Read<Node> {
        let (start, end) = self.span(node);
        let parts = children(node);
        let backquotes = parts[0].kind() == "`";
        let text = &self.settled.src[start..end];
        if !(backquotes || parts[0].kind() == "$(") || (backquotes && text.contains('\\')) {
            // Escapes inside backquotes are undone before the command is read,
            // so what the parser read is not what would run.
            return Err(Stop::new(
                start,
                "a backquoted command this cannot be sure of",
            ));
        }
        let inside = &parts[1..parts.len() - 1];
        let statements = if inside.iter().all(|p| p.kind() == "file_redirect") {
            vec![redirections_alone(self.only_redirections(inside)?)]
        } else {
            self.list(inside)?
        };
        let mut substitution = Node::new(Kind::CmdSubst, start, end).with(statements);
        substitution.marks.backquotes = backquotes;
        Ok(substitution)
    }

    /// The body of the here-document whose operator is at `at`.
    pub fn heredoc_body(&mut self, at: usize) -> Read<Option<Node>> {
        let found = self.settled.heredocs.iter().find(|h| h.at == at);
        let Some((body, last, quoted)) = found.map(|h| (h.body, h.last, h.quoted)) else {
            return Ok(None);
        };
        if body == last.0 {
            return Ok(None);
        }
        let mut word = Node::new(Kind::Word, body, last.1);
        let src = self.settled.src;
        let mut from = body;
        let mut at = body;
        while !quoted && at < last.0 {
            let mut ahead = src[at..last.0].chars();
            let Some(here) = ahead.next() else { break };
            let next = ahead.next().unwrap_or('\n');
            match here {
                '\\' => at += 1 + next.len_utf8(),
                '`' => {
                    let end = self.expand_at(&mut word, from, at, last.0)?;
                    (from, at) = (end, end);
                }
                '$' if next.is_ascii_alphanumeric() || "_@*#?$!-({[".contains(next) => {
                    let end = self.expand_at(&mut word, from, at, last.0)?;
                    (from, at) = (end, end);
                }
                '$' if src[at..last.0].starts_with(SPLIT_DOLLAR) => {
                    return Err(Stop::new(at, "a `$` split from what it expands"));
                }
                _ => at += here.len_utf8(),
            }
        }
        let value = &src[from..last.0];
        let rest = Node::new(Kind::Lit, from, last.1).text(value);
        word.children.push(rest);
        Ok(Some(word))
    }

    /// Reads one expansion out of a here-document, with the text before it,
    /// and says where it ends.
    fn expand_at(&self, word: &mut Node, from: usize, at: usize, to: usize) -> Read<usize> {
        let src = self.settled.src;
        if from < at {
            let before = Node::new(Kind::Lit, from, at).text(&src[from..at]);
            word.children.push(before);
        }
        let length = parameter(&src[at + 1..to], false);
        if src.as_bytes()[at] == b'$' && length > 0 {
            word.children
                .extend(self.short_parameter(at, at + 1 + length)?);
            return Ok(at + 1 + length);
        }
        let end = expansion_end(&src[..to], at)
            .ok_or_else(|| Stop::new(at, "an expansion with no end"))?;
        let mut read = file(&src[at..end], self.limits.within(at)?).map_err(|mut stop| {
            stop.at += at;
            stop
        })?;
        read.shift(at.cast_signed());
        let part = only(only(only(only(Some(read)))));
        let part = part.filter(|p| p.start == at && p.end == end && p.kind != Kind::Lit);
        word.children
            .push(part.ok_or_else(|| Stop::new(at, "an expansion this cannot place"))?);
        Ok(end)
    }

    /// The arithmetic in `from..to`, read as though it stood in `((…))`.
    pub fn arithmetic_text(&self, from: usize, to: usize) -> Read<Node> {
        let text = format!("(({}))", &self.settled.src[from..to]);
        let offset = from.cast_signed() - 2;
        let mut read = file(&text, self.limits.within(from)?).map_err(|mut stop| {
            stop.at = stop.at.saturating_add_signed(offset).min(to);
            stop
        })?;
        read.shift(offset);
        let command = only(only(Some(read))).filter(|c| c.kind == Kind::ArithmCmd);
        only(command).ok_or_else(|| Stop::new(from, "arithmetic this cannot place"))
    }

    /// Arithmetic with its commas, which are operators that associate left.
    pub fn arithmetic_list(&mut self, nodes: &[Ts<'_>], whole: Ts<'_>) -> Read<Node> {
        let mut sum: Option<Node> = None;
        for part in nodes.split(|n| n.kind() == ",") {
            let [only] = part else {
                return unmodelled(whole);
            };
            let right = self.arithmetic(*only)?;
            sum = Some(match sum {
                None => right,
                Some(left) => binary(Kind::BinaryArithm, left, ",", right),
            });
        }
        sum.map_or_else(|| unmodelled(whole), Ok)
    }

    fn arithmetic(&mut self, node: Ts<'_>) -> Read<Node> {
        let parts = children(node);
        match (node.kind(), parts.as_slice()) {
            ("binary_expression" | "variable_assignment", [left, op, right])
                if op.kind() != "=~" =>
            {
                let (left, right) = (self.arithmetic(*left)?, self.arithmetic(*right)?);
                Ok(binary(Kind::BinaryArithm, left, op.kind(), right))
            }
            ("ternary_expression", [test, _, yes, _, no]) => {
                let (yes, no) = (self.arithmetic(*yes)?, self.arithmetic(*no)?);
                let test = self.arithmetic(*test)?;
                let choice = binary(Kind::BinaryArithm, yes, ":", no);
                Ok(binary(Kind::BinaryArithm, test, "?", choice))
            }
            ("unary_expression", [op, operand]) | ("postfix_expression", [operand, op]) => {
                let inside = vec![self.arithmetic(*operand)?];
                let sum = Node::new(Kind::UnaryArithm, node.start_byte(), node.end_byte());
                Ok(sum.op(op.kind()).with(inside))
            }
            ("parenthesized_expression", [_, inside @ .., _]) => {
                let sum = self.arithmetic_list(inside, node)?;
                let group = Node::new(Kind::ParenArithm, node.start_byte(), node.end_byte());
                Ok(group.with(vec![sum]))
            }
            ("subscript", [name, ..]) => {
                let (start, end) = (node.start_byte(), node.end_byte());
                let param = self.lit(name.start_byte(), name.end_byte())?;
                let index = self.index(node)?;
                let element = Node::new(Kind::ParamExp, start, end).named(&param.value);
                let element = element.with(vec![param, index]);
                Ok(Node::new(Kind::Word, start, end).with(vec![element]))
            }
            _ => {
                let parts = self.parts(node)?;
                self.word(parts)
            }
        }
    }

    /// One side of a `[[ … ]]`, which may be several nodes that touch.
    pub fn test_operand(&mut self, nodes: &[Ts<'_>], whole: Ts<'_>) -> Read<Node> {
        let [node] = nodes else {
            return self.pattern(nodes)?.map_or_else(|| unmodelled(whole), Ok);
        };
        let parts = children(*node);
        let (start, end) = (node.start_byte(), node.end_byte());
        match (node.kind(), parts.as_slice()) {
            ("binary_expression", [left, op, right @ ..]) => {
                let left = self.test_operand(&[*left], whole)?;
                let right = self.test_operand(right, whole)?;
                let (op, spaced) = self.test_operator(*op);
                let joins = matches!(op, "&&" | "||");
                let compares = TEST_COMPARISONS.contains(&op)
                    && (spaced || matches!(op, "<" | ">"))
                    && (is_word(&left) || is_negated_word(&left))
                    && is_word(&right);
                if !(joins || compares) {
                    return Err(Stop::new(start, "a test that is not one condition"));
                }
                Ok(binary(Kind::BinaryTest, left, op, right))
            }
            ("unary_expression", [op, operand]) => {
                let inside = vec![self.test_operand(&[*operand], whole)?];
                let (op, _) = self.test_operator(*op);
                let asks = TEST_QUESTIONS.contains(&op) && is_word(&inside[0]);
                if !(op == "!" || asks) {
                    return Err(Stop::new(start, "a test that is not one condition"));
                }
                let op = match op {
                    "-a" => "-e",
                    "-h" => "-L",
                    other => other,
                };
                Ok(Node::new(Kind::UnaryTest, start, end).op(op).with(inside))
            }
            ("parenthesized_expression", [_, inside @ .., _]) => {
                let inside = vec![self.test_operand(inside, whole)?];
                Ok(Node::new(Kind::ParenTest, start, end).with(inside))
            }
            _ => self.pattern(nodes)?.map_or_else(|| unmodelled(whole), Ok),
        }
    }

    /// The operator of a test, and whether it stands apart from both sides. The
    /// parser reads a test by the rules of arithmetic, where it need not.
    fn test_operator(&self, node: Ts<'_>) -> (&str, bool) {
        let text = &self.settled.src[node.byte_range()];
        let start = node.end_byte() - text.trim_start().len();
        let op = text.trim();
        let blank = [' ', '\t', '\n'];
        let before = self.settled.src[..start].ends_with(blank);
        let after = self.settled.src[start + op.len()..].starts_with(blank);
        (op, before && after)
    }

    /// A word that may be a pattern, as a `case` arm or a test may hold.
    pub fn pattern(&mut self, nodes: &[Ts<'_>]) -> Read<Option<Node>> {
        let mut parts = Vec::new();
        for node in nodes {
            if matches!(node.kind(), "regex" | "extglob_pattern") {
                let text = &self.settled.src[node.byte_range()];
                let from = node.end_byte() - text.trim_start().len();
                let to = from + text.trim().len();
                self.gap(from, to, Inside::Braces, &mut parts)?;
            } else {
                parts.extend(self.parts(*node)?);
            }
        }
        let span = parts.first().zip(parts.last());
        let span = span.map(|(first, last)| (first.start, last.end));
        Ok(span.map(|(start, end)| Node::new(Kind::Word, start, end).with(parts)))
    }
}

fn is_word(node: &Node) -> bool {
    node.kind == Kind::Word
}

/// `! a`, which the parser binds tighter than the comparison after it.
fn is_negated_word(node: &Node) -> bool {
    node.kind == Kind::UnaryTest && node.op == "!" && node.children.iter().all(is_word)
}

/// The only child of a node that has one.
fn only(node: Option<Node>) -> Option<Node> {
    let mut children = node?.children;
    (children.len() == 1).then(|| children.remove(0))
}

fn binary(kind: Kind, left: Node, op: &str, right: Node) -> Node {
    Node::new(kind, left.start, right.end)
        .op(op)
        .with(vec![left, right])
}

/// The outermost expansions inside `from..to`, in source order.
fn expansions_in<'t>(node: Ts<'t>, from: usize, to: usize, into: &mut Vec<Ts<'t>>) {
    for child in children(node) {
        let inside = child.start_byte() >= from && child.end_byte() <= to;
        if inside && EXPANDS.contains(&child.kind()) {
            into.push(child);
        } else if child.end_byte() > from && child.start_byte() < to {
            expansions_in(child, from, to, into);
        }
    }
}
