//! The parser's tree mapped onto qwark's, statement by statement.
//!
//! Every kind of node is named here or refused. A kind nobody mapped is not
//! skipped, since what it holds would then be judged by no rule.

use super::node::{Kind, Node};
use super::settle::{Limits, Prefix, Settled, Ts, accounted, settle};
use super::source::{Read, Stop, blank};

/// What is needed while one command is mapped.
pub(super) struct Build<'a> {
    pub settled: Settled<'a>,
    pub limits: Limits,
}

/// Reads a command into a `File`.
pub(super) fn file(src: &str, limits: Limits) -> Read<Node> {
    let strange = |c: char| c.is_ascii_control() && !matches!(c, '\t' | '\n' | '\u{7f}');
    if let Some(at) = src.find(strange) {
        return Err(Stop::new(at, "a control character"));
    }
    let (settled, tree) = settle(src, limits)?;
    accounted(&tree, &settled)?;
    let mut build = Build { settled, limits };
    let statements = build.list(&children(tree.root_node()))?;
    build.all_claimed()?;

    let start = statements.first().map_or(0, |n| n.start);
    let end = statements.last().map_or(0, |n| n.end);
    Ok(Node::new(Kind::File, start, end).with(statements))
}

/// A node's children, comments and punctuation included.
pub(super) fn children<'t>(node: Ts<'t>) -> Vec<Ts<'t>> {
    (0..node.child_count())
        .filter_map(|i| node.child(i))
        .collect()
}

/// A refusal of a node nothing here maps.
pub(super) fn unmodelled<T>(node: Ts<'_>) -> Read<T> {
    let message = format!("`{}` is not modelled here", node.kind());
    Err(Stop::new(node.start_byte(), message))
}

/// A statement holding one command and nothing else.
pub(super) fn statement_of(command: Node) -> Node {
    Node::new(Kind::Stmt, command.start, command.end).with(vec![command])
}

/// The nodes between the first and the last, which are brackets or keywords.
fn inner<'s, 't>(nodes: &'s [Ts<'t>]) -> &'s [Ts<'t>] {
    nodes
        .get(1..nodes.len().saturating_sub(1))
        .unwrap_or_default()
}

impl Build<'_> {
    /// Everything replaced in the text has to be met again in the tree, at the
    /// place it was replaced for, or it was replaced for the wrong reason.
    fn all_claimed(&self) -> Read<()> {
        let settled = &self.settled;
        let prefix = settled.prefixes.iter().find(|p| !p.claimed);
        let bracket = settled.brackets.iter().find(|(_, claimed)| !claimed);
        let heredoc = settled.heredocs.iter().find(|h| !h.claimed);
        let left = prefix
            .map(|p| p.start)
            .or(bracket.map(|b| b.0))
            .or(heredoc.map(|h| h.at));
        left.map_or(Ok(()), |at| {
            Err(Stop::new(at, "a keyword that governs nothing"))
        })
    }

    /// Statements and what ends them. Backgrounding is a sibling `&` in the
    /// parser's tree and a mark on the statement in this one.
    pub fn list(&mut self, nodes: &[Ts<'_>]) -> Read<Vec<Node>> {
        let mut found: Vec<Node> = Vec::new();
        let mut open: Option<usize> = None;
        for node in nodes {
            match node.kind() {
                "comment" => found.push(comment(*node)),
                "\n" => open = None,
                ";" | "&" if self.on_its_line(open, node.start_byte()) => {
                    open = None;
                    end_statement(&mut found, *node);
                }
                ";" | "&" => return Err(Stop::new(node.start_byte(), "nothing to end here")),
                _ => {
                    self.separated(open, node.start_byte())?;
                    found.push(self.statement(*node)?);
                    open = Some(node.end_byte());
                }
            }
        }
        Ok(found)
    }

    /// Whether a statement is open and what ends it stands on the same line.
    fn on_its_line(&self, open: Option<usize>, start: usize) -> bool {
        open.is_some_and(|end| blank(&self.settled.text, end, start, false))
    }

    /// The statements of a block, which Bash will not have empty. The parser
    /// takes `{ }` and `then fi` without a murmur.
    fn filled(&mut self, nodes: &[Ts<'_>], at: usize) -> Read<Vec<Node>> {
        let inside = self.list(nodes)?;
        if !inside.iter().any(|n| n.kind == Kind::Stmt) {
            return Err(Stop::new(at, "a block with no command in it"));
        }
        Ok(inside)
    }

    /// Two statements with nothing between them have to be on two lines.
    fn separated(&self, open: Option<usize>, start: usize) -> Read<()> {
        let between = open.and_then(|end| self.settled.text.get(end..start));
        if between.is_some_and(|gap| !gap.contains('\n')) {
            return Err(Stop::new(start, "two statements with nothing between them"));
        }
        Ok(())
    }

    /// One statement, under whatever `time` or `coproc` stands before it.
    pub fn statement(&mut self, node: Ts<'_>) -> Read<Node> {
        if node.kind() == "list" {
            return self.joined_by(node, false);
        }
        let prefixes = self.claim_prefixes(node.start_byte());
        let mut statement = self.bare(node)?;
        for index in prefixes {
            statement = self.govern(index, statement)?;
        }
        Ok(statement)
    }

    /// The prefixes standing directly before `start`, nearest first.
    fn claim_prefixes(&mut self, mut start: usize) -> Vec<usize> {
        let Settled { text, prefixes, .. } = &mut self.settled;
        let mut claimed = Vec::new();
        let before =
            |p: &Prefix, start| !p.claimed && p.end <= start && blank(text, p.end, start, false);
        while let Some(index) = (0..prefixes.len())
            .filter(|i| before(&prefixes[*i], start))
            .max_by_key(|i| prefixes[*i].end)
        {
            prefixes[index].claimed = true;
            start = prefixes[index].start;
            claimed.push(index);
        }
        claimed
    }

    fn govern(&self, index: usize, statement: Node) -> Read<Node> {
        let prefix = &self.settled.prefixes[index];
        if statement.marks.negated {
            return Err(Stop::new(statement.start, "`!` after a keyword"));
        }
        // An option of `time` that is still here, split over lines or after
        // another, would be taken for the name of the command it times.
        let timed = self.settled.src[statement.start..].replace("\\\n", "");
        let first = timed.split([' ', '\t', '\n']).next();
        if prefix.kind == Kind::TimeClause && matches!(first, Some("-p" | "--")) {
            return Err(Stop::new(statement.start, "an option of `time`"));
        }
        let mut clause = Node::new(prefix.kind, prefix.start, statement.end);
        if let Some((start, end)) = prefix.name {
            clause.children.push(self.plain_word(start, end)?);
        }
        clause.children.push(statement);
        Ok(statement_of(clause))
    }

    fn bare(&mut self, node: Ts<'_>) -> Read<Node> {
        let parts = children(node);
        match node.kind() {
            "command"
            | "variable_assignment"
            | "variable_assignments"
            | "declaration_command"
            | "unset_command" => self.simple(&[node]),
            "redirected_statement" => self.redirected(&parts),
            "pipeline" => self.joined_by(node, true),
            "negated_command" => self.negated(node, &parts),
            "subshell" => self.group(Kind::Subshell, node),
            "compound_statement" if parts[0].kind() == "{" => self.group(Kind::Block, node),
            "compound_statement" => self.arithmetic_command(node),
            "function_definition" => self.function(node, &parts),
            "if_statement" => self.conditional(&parts),
            "while_statement" => self.while_loop(node, &parts),
            "for_statement" => self.word_loop(node, &parts),
            "c_style_for_statement" => self.counting_loop(node, &parts),
            "case_statement" => self.case(node, &parts),
            "test_command" => self.test(node, &parts),
            _ => unmodelled(node),
        }
    }

    fn group(&mut self, kind: Kind, node: Ts<'_>) -> Read<Node> {
        // `{` is a word to the shell, so `{rm x;}` runs a program named `{rm`.
        let opened = self.settled.text.as_bytes().get(node.start_byte() + 1);
        if kind == Kind::Block && !opened.is_some_and(|b| b" \t\n\\".contains(b)) {
            return Err(Stop::new(node.start_byte(), "`{` that is part of a word"));
        }
        let inside = self.filled(inner(&children(node)), node.start_byte())?;
        let group = Node::new(kind, node.start_byte(), node.end_byte());
        Ok(statement_of(group.with(inside)))
    }

    fn negated(&mut self, node: Ts<'_>, parts: &[Ts<'_>]) -> Read<Node> {
        let [bang, command] = parts else {
            return unmodelled(node);
        };
        if !blank(
            &self.settled.text,
            bang.end_byte(),
            command.start_byte(),
            false,
        ) {
            return Err(Stop::new(bang.start_byte(), "`!` with nothing on its line"));
        }
        let mut statement = self.statement(*command)?;
        statement.marks.negated = true;
        statement.start = bang.start_byte();
        Ok(statement)
    }

    /// Statements joined by operators, which associate to the left. A `!`
    /// before a pipeline is the whole pipeline's.
    fn joined_by(&mut self, node: Ts<'_>, pipe: bool) -> Read<Node> {
        let mut whole: Option<Node> = None;
        let mut op = "";
        for part in children(node) {
            match part.kind() {
                "comment" => {}
                "|" | "|&" | "&&" | "||" => op = part.kind(),
                _ => {
                    let right = self.statement(part)?;
                    whole = Some(match whole {
                        None => right,
                        Some(left) => join(left, op, right, pipe)?,
                    });
                }
            }
        }
        whole.map_or_else(|| unmodelled(node), Ok)
    }

    /// A statement with redirections after it.
    fn redirected(&mut self, parts: &[Ts<'_>]) -> Read<Node> {
        let is_redirect = |n: &Ts<'_>| n.kind().ends_with("_redirect");
        let is_simple = |n: &Ts<'_>| {
            is_redirect(n)
                || matches!(
                    n.kind(),
                    "command"
                        | "variable_assignment"
                        | "variable_assignments"
                        | "declaration_command"
                        | "unset_command"
                )
        };
        if parts.iter().all(is_simple) {
            return self.simple(parts);
        }
        let mut statement = self.statement(parts[0])?;
        let (words, redirections) = self.after_statement(&parts[1..])?;
        if !words.is_empty() || ends_in_call(&statement) {
            self.extend_call(&mut statement, &words, &redirections)?;
        }
        attach(&mut statement, redirections);
        Ok(statement)
    }

    /// Gives words to the last command of a statement. The parser hangs the
    /// end of `a && b > f c` off the whole of it, and `c` is `b`'s.
    fn extend_call(&self, statement: &mut Node, words: &[Node], redirections: &[Node]) -> Read<()> {
        let call = last_command(statement);
        let start = redirections.first().map_or(0, |r| r.start);
        let lasting = call.children.last().filter(|_| call.kind == Kind::CallExpr);
        let Some(last) = lasting.filter(|l| l.kind == Kind::Word) else {
            return Err(Stop::new(start, "words after a redirection of no command"));
        };
        let described = redirections
            .first()
            .is_some_and(|r| r.children.first().is_some_and(|c| c.kind == Kind::Lit));
        let braced = self.settled.src[last.start..last.end].ends_with('}');
        if last.end == start && (described || braced) {
            return Err(Stop::new(start, "a descriptor touching a word"));
        }
        call.children.extend(words.iter().cloned());
        call.end = call.children.last().map_or(call.end, |w| w.end);
        Ok(())
    }

    fn arithmetic_command(&mut self, node: Ts<'_>) -> Read<Node> {
        let sum = self.arithmetic_list(inner(&children(node)), node)?;
        let command = Node::new(Kind::ArithmCmd, node.start_byte(), node.end_byte());
        Ok(statement_of(command.with(vec![sum])))
    }

    fn function(&mut self, node: Ts<'_>, parts: &[Ts<'_>]) -> Read<Node> {
        let (Some(name), Some(body)) = (
            node.child_by_field_name("name"),
            node.child_by_field_name("body"),
        ) else {
            return unmodelled(node);
        };
        let mut statement = self.statement(body)?;
        let after: Vec<_> = parts
            .iter()
            .filter(|p| p.start_byte() >= body.end_byte())
            .copied()
            .collect();
        let redirections = self.only_redirections(&after)?;
        attach(&mut statement, redirections);

        let name = self.plain_word(name.start_byte(), name.end_byte())?;
        let text = self.settled.src[name.start..name.end].to_owned();
        let function = Node::new(Kind::FuncDecl, node.start_byte(), statement.end);
        let mut inside = name.children;
        inside.push(statement);
        Ok(statement_of(function.named(&text).with(inside)))
    }

    /// `if`, with each `elif` and `else` a clause inside the one before it.
    fn conditional(&mut self, parts: &[Ts<'_>]) -> Read<Node> {
        let end = parts.last().map_or(0, Ts::end_byte);
        let branches = parts
            .iter()
            .filter(|p| matches!(p.kind(), "elif_clause" | "else_clause"));
        let mut rest: Option<Node> = None;
        for branch in branches.rev() {
            let inside = children(*branch);
            rest = Some(self.branch(&inside, end, rest)?);
        }
        let own: Vec<_> = parts
            .iter()
            .filter(|p| !matches!(p.kind(), "elif_clause" | "else_clause" | "fi"))
            .copied()
            .collect();
        Ok(statement_of(self.branch(&own, end, rest)?))
    }

    fn branch(&mut self, parts: &[Ts<'_>], end: usize, rest: Option<Node>) -> Read<Node> {
        let start = parts.first().map_or(0, Ts::start_byte);
        let mut inside = Vec::new();
        for half in parts[1..].split(|p| p.kind() == "then") {
            inside.extend(self.filled(half, start)?);
        }
        inside.extend(rest);
        Ok(Node::new(Kind::IfClause, start, end).with(inside))
    }

    fn while_loop(&mut self, node: Ts<'_>, parts: &[Ts<'_>]) -> Read<Node> {
        let Some((body, condition)) = parts[1..].split_last() else {
            return unmodelled(node);
        };
        let mut inside = self.filled(condition, node.start_byte())?;
        inside.extend(self.body(*body)?);
        let clause = Node::new(Kind::WhileClause, node.start_byte(), node.end_byte());
        Ok(statement_of(clause.with(inside)))
    }

    /// `do … done`, or the braces a counting loop may have instead.
    fn body(&mut self, node: Ts<'_>) -> Read<Vec<Node>> {
        match node.kind() {
            "do_group" | "compound_statement" => {
                self.filled(inner(&children(node)), node.start_byte())
            }
            _ => unmodelled(node),
        }
    }

    fn word_loop(&mut self, node: Ts<'_>, parts: &[Ts<'_>]) -> Read<Node> {
        let (Some(name), Some(body)) = (
            node.child_by_field_name("variable"),
            node.child_by_field_name("body"),
        ) else {
            return unmodelled(node);
        };
        let name = self.plain_word(name.start_byte(), name.end_byte())?;
        let mut end = name.end;
        let mut inside = name.children;
        let after_in = parts.iter().skip_while(|p| p.kind() != "in");
        if let Some(word) = after_in.clone().next() {
            end = word.end_byte();
        }
        let values: Vec<_> = after_in
            .skip(1)
            .take_while(|p| !matches!(p.kind(), ";" | "\n" | "&" | "do_group"))
            .copied()
            .collect();
        let values = self.words(&values, false)?;
        end = values.last().map_or(end, |w| w.end);
        inside.extend(values);

        let header = Node::new(Kind::WordIter, name.start, end).with(inside);
        let mut whole = vec![header];
        whole.extend(self.body(body)?);
        let clause = Node::new(Kind::ForClause, node.start_byte(), node.end_byte());
        Ok(statement_of(clause.with(whole)))
    }

    fn counting_loop(&mut self, node: Ts<'_>, parts: &[Ts<'_>]) -> Read<Node> {
        let open = parts.iter().position(|p| p.kind() == "((");
        let close = parts.iter().position(|p| p.kind() == "))");
        let (Some(open), Some(close), Some(body)) = (open, close, node.child_by_field_name("body"))
        else {
            return unmodelled(node);
        };
        let mut sums = Vec::new();
        for part in parts[open + 1..close].split(|p| matches!(p.kind(), ";" | "\n")) {
            if !part.is_empty() {
                sums.push(self.arithmetic_list(part, node)?);
            }
        }
        let (start, end) = (parts[open].start_byte(), parts[close].end_byte());
        let mut inside = vec![Node::new(Kind::CStyleLoop, start, end).with(sums)];
        inside.extend(self.body(body)?);
        let clause = Node::new(Kind::ForClause, node.start_byte(), node.end_byte());
        Ok(statement_of(clause.with(inside)))
    }

    fn case(&mut self, node: Ts<'_>, parts: &[Ts<'_>]) -> Read<Node> {
        let Some(value) = node.child_by_field_name("value") else {
            return unmodelled(node);
        };
        let mut inside = self.words(&[value], false)?;
        for item in parts.iter().filter(|p| p.kind() == "case_item") {
            inside.push(self.case_item(*item)?);
        }
        let clause = Node::new(Kind::CaseClause, node.start_byte(), node.end_byte());
        Ok(statement_of(clause.with(inside)))
    }

    fn case_item(&mut self, node: Ts<'_>) -> Read<Node> {
        let parts = children(node);
        let Some(close) = parts.iter().position(|p| p.kind() == ")") else {
            return unmodelled(node);
        };
        let mut inside = Vec::new();
        for pattern in parts[..close].split(|p| matches!(p.kind(), "(" | "|")) {
            inside.extend(self.pattern(pattern)?);
        }
        let start = inside.first().map_or(node.start_byte(), |w| w.start);
        let body: Vec<_> = parts[close + 1..]
            .iter()
            .filter(|p| !matches!(p.kind(), ";;" | ";&" | ";;&"))
            .copied()
            .collect();
        inside.extend(self.list(&body)?);
        Ok(Node::new(Kind::CaseItem, start, node.end_byte()).with(inside))
    }

    fn test(&mut self, node: Ts<'_>, parts: &[Ts<'_>]) -> Read<Node> {
        if parts[0].kind() != "[[" {
            return unmodelled(node);
        }
        let condition = self.test_operand(inner(parts), node)?;
        let clause = Node::new(Kind::TestClause, node.start_byte(), node.end_byte());
        Ok(statement_of(clause.with(vec![condition])))
    }
}

/// Ends the last statement at a `;` or an `&`.
fn end_statement(found: &mut [Node], end: Ts<'_>) {
    if let Some(last) = found.iter_mut().rfind(|n| n.kind == Kind::Stmt) {
        last.end = end.end_byte();
        last.marks.background = end.kind() == "&";
    }
}

fn comment(node: Ts<'_>) -> Node {
    Node::new(Kind::Comment, node.start_byte(), node.end_byte())
}

fn join(mut left: Node, op: &str, right: Node, pipe: bool) -> Read<Node> {
    if pipe && right.marks.negated {
        return Err(Stop::new(right.start, "`!` inside a pipeline"));
    }
    let negated = pipe && std::mem::take(&mut left.marks.negated);
    let both = Node::new(Kind::BinaryCmd, left.start, right.end).op(op);
    let mut statement = statement_of(both.with(vec![left, right]));
    statement.marks.negated = negated;
    Ok(statement)
}

/// Whether a command is one that governs the statement inside it.
fn governs(node: &Node) -> bool {
    matches!(
        node.kind,
        Kind::BinaryCmd | Kind::TimeClause | Kind::CoprocClause
    )
}

/// The last command in a statement, through whatever joins or governs it.
fn last_command(statement: &mut Node) -> &mut Node {
    let mut node = statement;
    while !node.children.is_empty() && (node.kind == Kind::Stmt || governs(node)) {
        let last = if node.kind == Kind::Stmt {
            0
        } else {
            node.children.len() - 1
        };
        node = &mut node.children[last];
    }
    node
}

fn ends_in_call(statement: &Node) -> bool {
    let mut node = statement;
    while let Some(next) = match node.kind {
        Kind::Stmt => node.children.first(),
        _ if governs(node) => node.children.last(),
        _ => None,
    } {
        node = next;
    }
    node.kind == Kind::CallExpr
}

/// Gives redirections to the statement they follow, which in a pipeline is the
/// last one in it.
fn attach(statement: &mut Node, redirections: Vec<Node>) {
    let Some(last) = redirections.last().map(|r| r.end) else {
        return;
    };
    if let Some(command) = statement.children.first_mut().filter(|c| governs(c))
        && let Some(right) = command.children.last_mut()
    {
        attach(right, redirections);
        command.end = command.end.max(right.end);
    } else {
        statement.children.extend(redirections);
    }
    let inside = statement.children.first().map_or(0, |c| c.end);
    statement.end = statement.end.max(last).max(inside);
}
