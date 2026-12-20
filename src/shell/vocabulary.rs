//! The names a rule file may use for what is in a tree.

use super::node::Kind;

/// Whether a rule file names a node type the mapping can produce.
///
/// A name it cannot produce would match nothing for ever, which reads exactly
/// like a rule that is working, so the rule file is refused at load. Five names
/// the Go build knows are refused here for that reason: `BraceExp`,
/// `Expansion`, `Replace`, `Slice` and `TestDecl`, none of which any Bash
/// command produces in either build.
#[must_use]
pub fn known_node(name: &str) -> bool {
    Kind::ALL.iter().any(|kind| kind.name() == name)
}

/// Whether a rule file names a statement flag that exists.
///
/// `Coprocess` is mksh's `|&` and `Disown` is zsh's `&|` and `&!`. Bash has
/// neither, so a command written with one does not parse and is refused before
/// any rule: the names are accepted because nothing gets past a rule that uses
/// them.
#[must_use]
pub fn known_flag(name: &str) -> bool {
    ["Negated", "Background", "Coprocess", "Disown"].contains(&name)
}
