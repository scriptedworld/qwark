//! Simple commands: their words, assignments and redirections.
//!
//! The parser's idea of where a word ends is not used. A command is flattened
//! to its smallest pieces in source order, and pieces that touch are one word,
//! which is the shell's own rule.

use super::build::{Build, children, statement_of, unmodelled};
use super::node::{Kind, Node};
use super::settle::Ts;
use super::source::{Inside, Read, Stop, blank, is_name, joined, literal, parameter};

/// One piece of a simple command.
pub(super) enum Piece {
    /// Part of a word.
    Part(Node),
    /// An assignment, whole.
    Assign(Node),
    /// A redirection waiting for its word, and whether it names a descriptor.
    Operator(Node, bool),
}

impl Piece {
    fn span(&self) -> (usize, usize) {
        match self {
            Self::Part(node) | Self::Assign(node) | Self::Operator(node, _) => {
                (node.start, node.end)
            }
        }
    }
}

/// A simple command put back together.
#[derive(Default)]
struct Simple {
    assigns: Vec<Node>,
    words: Vec<Node>,
    redirections: Vec<Node>,
    /// The redirection waiting for its word.
    pending: Option<Node>,
    /// The parts of the word being gathered.
    group: Vec<Node>,
}

/// Words that begin a construct of their own. Read as a command word, each
/// means the parser did not see the construct.
const RESERVED: &[&str] = &[
    "!", "{", "}", "[[", "]]", "if", "then", "elif", "else", "fi", "for", "select", "while",
    "until", "do", "done", "case", "esac", "function", "coproc",
];

const DECLARATIONS: &[&str] = &[
    "declare", "typeset", "export", "readonly", "local", "nameref",
];

impl Build<'_> {
    /// A simple command and its redirections, from the nodes they are in.
    pub fn simple(&mut self, nodes: &[Ts<'_>]) -> Read<Node> {
        let simple = self.collect(nodes)?;
        let parts = [&simple.assigns, &simple.words, &simple.redirections];
        let start = parts.iter().filter_map(|p| p.first()).map(|n| n.start);
        let start = start.min().unwrap_or_default();
        let last = simple.redirections.last().map_or(0, |r| r.end);

        let Simple {
            assigns,
            words,
            redirections,
            ..
        } = simple;
        let before = redirections.first().is_some_and(|r| r.start == start);
        let mut statement = Node::new(Kind::Stmt, start, last);
        if !(assigns.is_empty() && words.is_empty()) {
            let command = self.command(assigns, words, before)?;
            statement.end = last.max(command.end);
            statement.children.push(command);
        }
        statement.children.extend(redirections);
        Ok(statement)
    }

    /// The redirections after a statement, and the words among them.
    pub fn after_statement(&mut self, nodes: &[Ts<'_>]) -> Read<(Vec<Node>, Vec<Node>)> {
        let simple = self.collect(nodes)?;
        Ok((simple.words, simple.redirections))
    }

    /// Redirections after something that takes no words of its own.
    pub fn only_redirections(&mut self, nodes: &[Ts<'_>]) -> Read<Vec<Node>> {
        let simple = self.collect(nodes)?;
        let stray = simple.words.first().or(simple.assigns.first());
        stray.map_or(Ok(simple.redirections), |word| {
            Err(Stop::new(
                word.start,
                "a word after a redirected compound command",
            ))
        })
    }

    /// The words in some nodes, with nothing else among them.
    pub fn words(&mut self, nodes: &[Ts<'_>], newlines: bool) -> Read<Vec<Node>> {
        let mut pieces = Vec::new();
        for node in nodes {
            pieces.extend(self.parts(*node)?.into_iter().map(Piece::Part));
        }
        Ok(self.assemble(pieces, newlines)?.words)
    }

    fn collect(&mut self, nodes: &[Ts<'_>]) -> Read<Simple> {
        let mut pieces = Vec::new();
        for node in nodes {
            self.flatten(*node, &mut pieces)?;
        }
        self.assemble(pieces, false)
    }

    fn flatten(&mut self, node: Ts<'_>, into: &mut Vec<Piece>) -> Read<()> {
        match node.kind() {
            "command"
            | "command_name"
            | "variable_assignments"
            | "declaration_command"
            | "unset_command" => {
                for child in children(node) {
                    self.flatten(child, into)?;
                }
            }
            "variable_assignment" => into.push(Piece::Assign(self.assignment(node)?)),
            "file_redirect" | "herestring_redirect" => self.redirection(node, into)?,
            "subshell" | "comment" => return unmodelled(node),
            _ => into.extend(self.parts(node)?.into_iter().map(Piece::Part)),
        }
        Ok(())
    }

    /// The operator, and then its destination and whatever words the parser
    /// hung off it as further destinations. Which is which is settled by what
    /// touches what, like every other word.
    fn redirection(&mut self, node: Ts<'_>, into: &mut Vec<Piece>) -> Read<()> {
        let mut descriptor = None;
        for child in children(node) {
            match child.kind() {
                "file_descriptor" => {
                    descriptor = Some(self.lit(child.start_byte(), child.end_byte())?);
                }
                kind if !child.is_named() && kind.starts_with(['<', '>', '&']) => {
                    self.operator(child, descriptor.take(), into)?;
                }
                _ => into.extend(self.parts(child)?.into_iter().map(Piece::Part)),
            }
        }
        Ok(())
    }

    fn operator(
        &mut self,
        node: Ts<'_>,
        descriptor: Option<Node>,
        into: &mut Vec<Piece>,
    ) -> Read<()> {
        let at = node.start_byte();
        let heredoc = self.settled.heredocs.iter_mut().find(|h| h.at == at);
        let op = heredoc.map_or_else(
            || node.kind(),
            |heredoc| {
                heredoc.claimed = true;
                heredoc.op
            },
        );
        // `>&-` is one token to the parser and an operator and a word here.
        let closes = op.strip_suffix('-').filter(|rest| rest.ends_with('&'));
        let op = closes.unwrap_or(op);

        let start = descriptor.as_ref().map_or(at, |d| d.start);
        let described = descriptor.is_some();
        let mut redirect = Node::new(Kind::Redirect, start, at + op.len()).op(op);
        redirect.children.extend(descriptor);
        into.push(Piece::Operator(redirect, described));
        if closes.is_some() {
            into.push(Piece::Part(self.lit(at + op.len(), node.end_byte())?));
        }
        Ok(())
    }

    /// Puts pieces back together as the shell would.
    fn assemble(&mut self, pieces: Vec<Piece>, newlines: bool) -> Read<Simple> {
        let mut simple = Simple::default();
        let mut last: Option<(usize, bool)> = None;
        for piece in pieces {
            let (start, end) = piece.span();
            let text = &self.settled.text;
            let touches = last.is_some_and(|(to, _)| joined(text, to, start));
            if !last.is_none_or(|(to, _)| blank(text, to, start, newlines)) {
                return Err(Stop::new(start, "a command over two lines"));
            }
            let after_part = last.is_some_and(|(_, part)| part);
            last = Some((end, matches!(piece, Piece::Part(_))));
            self.take(&mut simple, piece, touches, after_part)?;
        }
        self.finish(&mut simple)?;
        if let Some(op) = simple.pending {
            return Err(Stop::new(op.start, "a redirection to nothing"));
        }
        Ok(simple)
    }

    /// Adds one piece, ending the word before it unless it is more of that.
    fn take(
        &mut self,
        simple: &mut Simple,
        piece: Piece,
        touches: bool,
        after_part: bool,
    ) -> Read<()> {
        let start = piece.span().0;
        let continues = touches && after_part;
        let (is_part, is_operator) = (
            matches!(piece, Piece::Part(_)),
            matches!(piece, Piece::Operator(..)),
        );
        if !(is_operator || (is_part && continues)) {
            self.finish(simple)?;
        }
        let waiting = simple.pending.is_some();
        let wrong = match &piece {
            Piece::Part(_) if touches && !after_part && !waiting => "a word touching an assignment",
            Piece::Assign(_) if touches || waiting => "an assignment touching a word",
            Piece::Operator(_, true) if touches => "a descriptor touching a word",
            _ => "",
        };
        if !wrong.is_empty() {
            return Err(Stop::new(start, wrong));
        }
        match piece {
            Piece::Part(part) => simple.group.push(part),
            Piece::Assign(assign) => simple.assigns.push(assign),
            Piece::Operator(op, _) => self.operate(simple, op, touches)?,
        }
        Ok(())
    }

    fn operate(&mut self, simple: &mut Simple, mut op: Node, touches: bool) -> Read<()> {
        let group = &simple.group;
        let variable = group
            .first()
            .zip(group.last())
            .map(|(a, b)| (a.start, b.end));
        if let Some((from, to)) = variable.filter(|_| touches && simple.pending.is_none()) {
            let closed = self.settled.src[from..to].replace("\\\n", "");
            if closed.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Stop::new(from, "a descriptor split from its operator"));
            }
        }
        let variable = variable.filter(|(from, to)| {
            let text = &self.settled.src[*from..*to];
            let name = text.strip_prefix('{').and_then(|t| t.strip_suffix('}'));
            touches && simple.pending.is_none() && name.is_some_and(is_name)
        });
        if let Some((from, to)) = variable {
            simple.group.clear();
            op.start = from;
            op.children.insert(0, self.lit(from, to)?);
        }
        self.finish(simple)?;
        if simple.pending.is_some() {
            return Err(Stop::new(op.start, "a redirection to nothing"));
        }
        simple.pending = Some(op);
        Ok(())
    }

    /// Ends the word being gathered: the destination of a redirection that is
    /// waiting for one, and otherwise a word of the command.
    fn finish(&mut self, simple: &mut Simple) -> Read<()> {
        if simple.group.is_empty() {
            return Ok(());
        }
        let word = self.word(std::mem::take(&mut simple.group))?;
        let Some(mut redirect) = simple.pending.take() else {
            simple.words.push(word);
            return Ok(());
        };
        let at = redirect.end - redirect.op.len();
        redirect.end = word.end;
        redirect.children.push(word);
        if let Some(body) = self.heredoc_body(at)? {
            redirect.end = body.end;
            redirect.children.push(body);
        }
        simple.redirections.push(redirect);
        Ok(())
    }

    /// One word from the pieces that touch.
    pub fn word(&self, parts: Vec<Node>) -> Read<Node> {
        let bare_dollar = |n: &Node| n.kind == Kind::Lit && n.value == "$";
        let mut merged: Vec<Node> = Vec::new();
        for mut part in parts {
            match merged.last_mut() {
                Some(last) if last.kind == Kind::Lit && part.kind == Kind::Lit => {
                    last.end = part.end;
                    last.value.clear();
                }
                Some(last) if bare_dollar(last) && part.kind == Kind::DblQuoted => {
                    part.start = last.start;
                    part.marks.dollar = true;
                    *last = part;
                }
                _ => merged.push(part),
            }
        }
        let start = merged.first().map_or(0, |p| p.start);
        let end = merged.last().map_or(0, |p| p.end);
        let mut whole = Vec::new();
        for part in merged {
            if part.kind != Kind::Lit {
                whole.push(part);
                continue;
            }
            let text = &self.settled.src[part.start..part.end];
            let opens = text.ends_with('$') && !text.ends_with("\\$") && part.end < end;
            let split = self.literal_parts(part.start, part.end)?;
            let comments = part.start == start && text.starts_with('#');
            let alone = split.last().is_some_and(|p| p.kind == Kind::Lit);
            if comments || (opens && alone) {
                let message = "a word this cannot be sure of the end of";
                return Err(Stop::new(part.start, message));
            }
            whole.extend(split);
        }
        Ok(Node::new(Kind::Word, start, end).with(whole))
    }

    /// Literal text, and any `$x` in it the parser did not see. It gives up on
    /// one that follows text inside a word, and leaves the `$` by itself.
    fn literal_parts(&self, start: usize, end: usize) -> Read<Vec<Node>> {
        let src = self.settled.src;
        let mut parts = Vec::new();
        let (mut from, mut at) = (start, start);
        while at < end {
            let length = match src.as_bytes()[at] {
                b'\\' => {
                    at += 2;
                    continue;
                }
                b'$' => parameter(&src[at + 1..end], false),
                _ => 0,
            };
            if length == 0 {
                at += 1;
                continue;
            }
            if from < at {
                parts.push(self.lit(from, at)?);
            }
            parts.extend(self.short_parameter(at, at + 1 + length)?);
            at += 1 + length;
            from = at;
        }
        if from < end {
            parts.push(self.lit(from, end)?);
        }
        Ok(parts)
    }

    /// A word that is one run of literal text.
    pub fn plain_word(&self, start: usize, end: usize) -> Read<Node> {
        self.word(vec![self.lit(start, end)?])
    }

    /// A literal, its text checked when the word it is in is put together.
    pub fn lit(&self, start: usize, end: usize) -> Read<Node> {
        let value = literal(self.settled.src, start, end, Inside::Word)?;
        Ok(Node::new(Kind::Lit, start, end).text(&value))
    }

    /// What the words come to: an invocation, a declaration or a `let`.
    fn command(&mut self, mut assigns: Vec<Node>, words: Vec<Node>, before: bool) -> Read<Node> {
        let src = self.settled.src;
        let assigned = assigns.first().map_or(usize::MAX, |a| a.start);
        let keyword = words.first().filter(|w| w.start < assigned);
        let keyword = keyword.map_or("", |w| &src[w.start..w.end]);
        let special = keyword == "let" || keyword == "time" || DECLARATIONS.contains(&keyword);
        if RESERVED.contains(&keyword) || (special && before) {
            let message = format!("`{keyword}` where a command was expected");
            return Err(Stop::new(words[0].start, message));
        }
        if DECLARATIONS.contains(&keyword) {
            return self.declaration(&words, assigns);
        }
        if !(keyword.is_empty() || assigns.is_empty()) {
            return Err(Stop::new(assigned, "an assignment after a command word"));
        }
        match keyword {
            "let" => return self.let_clause(&words),
            "time" if words.len() == 1 => {
                return Ok(Node::new(Kind::TimeClause, words[0].start, words[0].end));
            }
            "time" => return Err(Stop::new(words[0].start, "`time` governing nothing")),
            _ => {}
        }
        self.claim_bracket(&words);

        let mut args = Vec::new();
        for word in words {
            if args.is_empty() {
                self.closed_up(&word)?;
            }
            match self.assignment_in(&word)? {
                Some(assign) if args.is_empty() => assigns.push(assign),
                _ => args.push(word),
            }
        }
        if args.is_empty() {
            return Ok(call(assigns, args));
        }
        let shaped = |n: &Node| n.kind == Kind::ArrayExpr || n.marks.dollar;
        if let Some(array) = assigns.iter().find(|a| a.children.iter().any(shaped)) {
            return Err(Stop::new(
                array.start,
                "an array assigned in front of a command",
            ));
        }
        Ok(call(assigns, args))
    }

    fn claim_bracket(&mut self, words: &[Node]) {
        let first = words.first().map(|w| w.start);
        let mut brackets = self.settled.brackets.iter_mut();
        if let Some(bracket) = brackets.find(|(at, _)| Some(*at) == first) {
            bracket.1 = true;
        }
    }

    /// Refuses a word split over lines that is a keyword or an assignment once
    /// the shell has closed it up, which the parser takes for a program's name.
    fn closed_up(&self, word: &Node) -> Read<()> {
        let text = &self.settled.src[word.start..word.end];
        if !text.contains("\\\n") {
            return Ok(());
        }
        let closed = text.replace("\\\n", "");
        let keyword = closed.as_str();
        let keyword = matches!(keyword, "let" | "time")
            || RESERVED.contains(&keyword)
            || DECLARATIONS.contains(&keyword);
        let assigns = closed.split_once('=').is_some_and(|(name, _)| {
            let name = name.strip_suffix('+').unwrap_or(name);
            is_name(name.split('[').next().unwrap_or_default())
        });
        if keyword || assigns {
            let message = "a keyword or an assignment split over lines";
            return Err(Stop::new(word.start, message));
        }
        Ok(())
    }

    /// A word that is an assignment, where the parser gave it as a word.
    fn assignment_in(&self, word: &Node) -> Read<Option<Node>> {
        let Some(first) = word.children.first().filter(|p| p.kind == Kind::Lit) else {
            return Ok(None);
        };
        let text = &self.settled.src[first.start..first.end];
        let length = text
            .bytes()
            .take_while(|b| *b == b'_' || b.is_ascii_alphanumeric())
            .count();
        let (name, rest) = text.split_at(length);
        let op = if rest.starts_with("+=") {
            2
        } else {
            usize::from(rest.starts_with('='))
        };
        if !is_name(name) || (op == 0 && !rest.starts_with('[')) {
            return Ok(None);
        }
        if op == 0 {
            let message = "an indexed assignment the parser did not see";
            return if rest.contains("]=") || rest.contains("]+=") {
                Err(Stop::new(word.start, message))
            } else {
                Ok(None)
            };
        }
        let name_end = first.start + length;
        let value_start = name_end + op;
        let mut assign = Node::new(Kind::Assign, word.start, word.end).named(name);
        assign.children.push(self.lit(first.start, name_end)?);
        let mut parts = Vec::new();
        if value_start < first.end {
            parts.push(self.lit(value_start, first.end)?);
        }
        parts.extend(word.children[1..].iter().cloned());
        if !parts.is_empty() {
            assign.children.push(self.word(parts)?);
        }
        Ok(Some(assign))
    }

    fn declaration(&mut self, words: &[Node], assigns: Vec<Node>) -> Read<Node> {
        let mut args = assigns;
        for word in &words[1..] {
            self.closed_up(word)?;
            args.push(match self.assignment_in(word)? {
                Some(assign) => assign,
                None => self.naked(word)?,
            });
        }
        args.sort_by_key(|arg| arg.start);
        let end = args.last().map_or(words[0].end, |a| a.end);
        Ok(Node::new(Kind::DeclClause, words[0].start, end).with(args))
    }

    /// A word of a declaration with no `=`: a name, or an option.
    fn naked(&self, word: &Node) -> Read<Node> {
        let text = &self.settled.src[word.start..word.end];
        let assign = Node::new(Kind::Assign, word.start, word.end);
        if is_name(text) {
            return Ok(assign.named(text).with(word.children.clone()));
        }
        let literal = word.children.iter().find(|p| p.kind == Kind::Lit);
        if literal.is_some_and(|l| l.start == word.start && l.value.contains('=')) {
            return Err(Stop::new(
                word.start,
                "a declaration of something not a name",
            ));
        }
        Ok(assign.with(vec![word.clone()]))
    }

    fn let_clause(&mut self, words: &[Node]) -> Read<Node> {
        let mut sums = Vec::new();
        for word in &words[1..] {
            sums.push(self.arithmetic_text(word.start, word.end)?);
        }
        let Some(end) = sums.last().map(|s| s.end) else {
            return Err(Stop::new(words[0].start, "`let` with nothing to evaluate"));
        };
        Ok(Node::new(Kind::LetClause, words[0].start, end).with(sums))
    }

    /// An assignment the parser saw. Its value has to touch its operator: in
    /// `A= ls` the value is empty and `ls` is the command.
    fn assignment(&mut self, node: Ts<'_>) -> Read<Node> {
        let parts = children(node);
        let [name, op, value @ ..] = parts.as_slice() else {
            return unmodelled(node);
        };
        let text = &self.settled.src;
        if name.end_byte() != op.start_byte() || !matches!(op.kind(), "=" | "+=") {
            return unmodelled(node);
        }
        let variable = if name.kind() == "subscript" {
            name.child(0).unwrap_or(*name)
        } else {
            *name
        };
        let spelled = &text[variable.byte_range()];
        if !is_name(spelled) {
            return Err(Stop::new(name.start_byte(), "an assignment to no name"));
        }
        let mut assign = Node::new(Kind::Assign, node.start_byte(), op.end_byte()).named(spelled);
        assign
            .children
            .push(self.lit(variable.start_byte(), variable.end_byte())?);
        if let Some(first) = value.first() {
            if !joined(&self.settled.text, op.end_byte(), first.start_byte()) {
                return Err(Stop::new(
                    first.start_byte(),
                    "a value apart from its assignment",
                ));
            }
            let value = self.value(value)?;
            assign.end = value.end;
            assign.children.push(value);
        }
        if name.kind() == "subscript" {
            let mut index = self.index(*name)?;
            // Marked so that an indexed assignment in front of a command can
            // be told from a plain one.
            index.marks.dollar = true;
            assign.children.push(index);
        }
        Ok(assign)
    }

    fn value(&mut self, nodes: &[Ts<'_>]) -> Read<Node> {
        if nodes[0].kind() == "array" {
            return self.array(nodes[0]);
        }
        let mut words = self.words(nodes, false)?;
        match words.len() {
            1 => Ok(words.remove(0)),
            _ => unmodelled(nodes[0]),
        }
    }

    fn array(&mut self, node: Ts<'_>) -> Read<Node> {
        let parts = children(node);
        let inside: Vec<_> = parts
            .iter()
            .filter(|p| !matches!(p.kind(), "(" | ")" | "comment"))
            .copied()
            .collect();
        let mut elements = Vec::new();
        for word in self.words(&inside, true)? {
            if self.settled.src[word.start..].starts_with('[') {
                return Err(Stop::new(word.start, "an array element with an index"));
            }
            elements.push(Node::new(Kind::ArrayElem, word.start, word.end).with(vec![word]));
        }
        Ok(Node::new(Kind::ArrayExpr, node.start_byte(), node.end_byte()).with(elements))
    }
}

/// An invocation, or assignments with none.
fn call(assigns: Vec<Node>, args: Vec<Node>) -> Node {
    let mut inside = assigns;
    inside.extend(args);
    let start = inside.first().map_or(0, |n| n.start);
    let end = inside.last().map_or(0, |n| n.end);
    Node::new(Kind::CallExpr, start, end).with(inside)
}

/// A statement of nothing but redirections, as `$(< file)` holds.
pub(super) fn redirections_alone(redirections: Vec<Node>) -> Node {
    let start = redirections.first().map_or(0, |r| r.start);
    let end = redirections.last().map_or(0, |r| r.end);
    let mut statement = statement_of(Node::new(Kind::Redirect, start, end));
    statement.children = redirections;
    statement
}
