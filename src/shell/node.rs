//! The tree qwark judges, in the words a rule file uses.
//!
//! The names are qwark's own vocabulary. Every rule file is written in them, so
//! they stay as they are whichever parser reads the command, and the parser's
//! tree is mapped onto them by this module's siblings.

macro_rules! kinds {
    ($($name:ident: $doc:literal,)*) => {
        /// What a node is. The variant names are what a rule file spells.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Kind {
            $(#[doc = $doc] $name,)*
        }

        impl Kind {
            /// Every kind the mapping can produce.
            pub const ALL: &'static [Self] = &[$(Self::$name,)*];

            /// The name as a rule file spells it.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$name => stringify!($name),)*
                }
            }
        }
    };
}

kinds! {
    ArithmCmd: "`((x=1))`, a command that evaluates.",
    BinaryCmd: "Two statements joined by a pipe, `&&` or `||`.",
    Block: "`{ ls; }`.",
    CallExpr: "A plain invocation, or assignments with no command.",
    CaseClause: "`case x in a) ls;; esac`.",
    CoprocClause: "`coproc ls`.",
    DeclClause: "`export`, `declare`, `readonly`, `local`, `typeset`, `nameref`.",
    ForClause: "`for` in either form, and `select`.",
    FuncDecl: "A function definition.",
    IfClause: "`if`, and each `elif` and `else` within it.",
    LetClause: "`let x=1`.",
    Subshell: "`(ls)`.",
    TestClause: "`[[ -f x ]]`.",
    TimeClause: "`time ls`.",
    WhileClause: "`while` and `until`.",
    File: "The whole command.",
    Stmt: "One statement: a command, its redirections and its flags.",
    Comment: "`# text`.",
    Assign: "One assignment, or one word of a declaration.",
    ArrayElem: "One element of an array value.",
    ArrayExpr: "`(a b)` as the value of an assignment.",
    CaseItem: "One arm of a `case`.",
    Redirect: "One redirection, here-documents among them.",
    Word: "One word, of one or more parts.",
    WordIter: "`x in a b`, the header of a `for`.",
    ArithmExp: "`$((1+1))`.",
    CmdSubst: "`$(ls)` in either spelling.",
    DblQuoted: "A double-quoted run.",
    ExtGlob: "`!(a|b)`.",
    Lit: "Literal text.",
    ParamExp: "`$HOME`, `${HOME}`.",
    ProcSubst: "`<(ls)` and `>(ls)`.",
    SglQuoted: "A single-quoted run, `$'...'` included.",
    BinaryArithm: "Two arithmetic operands and their operator.",
    BinaryTest: "Two test operands and their operator.",
    CStyleLoop: "`((i=0;i<3;i++))`, the header of a `for`.",
    ParenArithm: "A parenthesised arithmetic expression.",
    ParenTest: "A parenthesised test.",
    UnaryArithm: "One arithmetic operand and its operator.",
    UnaryTest: "One test operand and its operator.",
}

/// What a node carries besides its kind and its place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Marks {
    /// The statement is negated with `!`.
    pub negated: bool,
    /// The statement is ended by `&`.
    pub background: bool,
    /// The quoting is the `$'...'` or `$"..."` form.
    pub dollar: bool,
    /// The command substitution is the backquoted form.
    pub backquotes: bool,
}

/// One node: its kind, the bytes of the source it covers, and what is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// What it is.
    pub kind: Kind,
    /// The first byte it covers.
    pub start: usize,
    /// The byte after the last it covers.
    pub end: usize,
    /// The operator, for a node whose meaning is its operator.
    pub op: String,
    /// The identifier it introduces or refers to.
    pub name: String,
    /// The text of a literal or a single-quoted run, escapes unresolved.
    pub value: String,
    /// Its flags.
    pub marks: Marks,
    /// Its children, in the order they are walked.
    pub children: Vec<Node>,
}

impl Node {
    /// A node with nothing in it yet.
    #[must_use]
    pub fn new(kind: Kind, start: usize, end: usize) -> Self {
        Self {
            kind,
            start,
            end,
            op: String::new(),
            name: String::new(),
            value: String::new(),
            marks: Marks::default(),
            children: Vec::new(),
        }
    }

    /// The same node holding `children`.
    #[must_use]
    pub fn with(mut self, children: Vec<Self>) -> Self {
        self.children = children;
        self
    }

    /// The same node with an operator.
    #[must_use]
    pub fn op(mut self, op: &str) -> Self {
        op.clone_into(&mut self.op);
        self
    }

    /// The same node with a name.
    #[must_use]
    pub fn named(mut self, name: &str) -> Self {
        name.clone_into(&mut self.name);
        self
    }

    /// The same node with text.
    #[must_use]
    pub fn text(mut self, value: &str) -> Self {
        value.clone_into(&mut self.value);
        self
    }

    /// Calls `visit` with every node below and including this one and its
    /// depth, parents before children and in source order.
    pub fn walk<'a>(&'a self, visit: &mut impl FnMut(&'a Self, usize)) {
        self.descend(0, visit);
    }

    fn descend<'a>(&'a self, depth: usize, visit: &mut impl FnMut(&'a Self, usize)) {
        visit(self, depth);
        for child in &self.children {
            child.descend(depth + 1, visit);
        }
    }

    /// Moves the node and everything in it by `by` bytes.
    pub(crate) fn shift(&mut self, by: isize) {
        self.start = self.start.saturating_add_signed(by);
        self.end = self.end.saturating_add_signed(by);
        for child in &mut self.children {
            child.shift(by);
        }
    }
}
