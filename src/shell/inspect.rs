//! The outline of a tree, to be read while writing a rule.

use std::fmt::Write as _;

use super::node::{Kind, Node};
use super::{Parsed, one_line};

/// The column the source text starts at.
const TYPE_COLUMN: usize = 44;

/// One line per node, indented by depth: the node type as a rule file spells
/// it, the source it covers, and what tells it from others of its type.
#[must_use]
pub fn outline(parsed: &Parsed) -> String {
    let mut out = String::new();
    parsed.file.walk(&mut |node, depth| {
        let label = format!("{}{}", "  ".repeat(depth), node.kind.name());
        let text = one_line(parsed.text(node));
        let pad = TYPE_COLUMN.saturating_sub(label.len()).max(1);
        let _ = write!(out, "{label}{}", " ".repeat(pad));
        if !text.is_empty() {
            let _ = write!(out, "│ {text}");
        }
        let detail = detail(node);
        if !detail.is_empty() {
            let _ = write!(out, "   {detail}");
        }
        out.push('\n');
    });
    out
}

fn detail(node: &Node) -> String {
    if !node.op.is_empty() {
        return format!("op={}", node.op);
    }
    if !node.name.is_empty() {
        let label = if node.kind == Kind::ParamExp {
            "param"
        } else {
            "name"
        };
        return format!("{label}={}", node.name);
    }
    let set = [
        (node.marks.negated, "negated"),
        (node.marks.background, "background"),
        (node.marks.backquotes, "backquotes"),
    ];
    let names = set.iter().filter(|(is_set, _)| *is_set);
    names.map(|(_, name)| *name).collect::<Vec<_>>().join(",")
}
