//! What one rule file may say, and nothing of what it means.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::policy::ShellPolicy;
use crate::command::Declaration;

/// One rule file as written.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct File {
    pub shell: Option<ShellPolicy>,
    pub declarations: Option<Declarations>,
    pub group: BTreeMap<String, RawGroup>,
    pub command: BTreeMap<String, Declaration>,
    pub rule: Vec<RawRule>,
}

/// Whether a command must be described before it may run. Each switch absent
/// means the strict answer, so saying nothing can never turn a refusal off.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct Declarations {
    pub required: Option<bool>,
    pub accounted: Option<bool>,
    pub default: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawGroup {
    #[serde(rename = "match")]
    pub compares: String,
    pub members: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawRule {
    pub id: String,
    pub action: String,
    pub reason: String,
    #[serde(rename = "match")]
    pub combines: String,
    pub tag: String,
    pub ttl: i64,
    pub clause: Vec<RawClause>,
}

/// One clause. An `agent` stated as empty names the main session, and one not
/// stated covers every caller, so it has to be told whether it was stated.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawClause {
    pub nodes: Vec<String>,
    pub flags: Vec<String>,
    pub ops: Vec<String>,
    pub fact: String,
    pub index: String,
    pub option: String,
    pub kind: String,
    pub tag: String,
    pub agent: Option<String>,
    pub cwd: String,
    pub reading: String,
    pub group: String,
    pub value: Option<String>,
    pub partial: Option<String>,
    pub pattern: Option<String>,
    pub absent: bool,
}

const TOP: &[&str] = &["shell", "declarations", "group", "command", "rule"];
const SHELL: &[&str] = &["allow"];
const DECLARATIONS: &[&str] = &["required", "accounted", "default"];
const GROUP: &[&str] = &["match", "members"];
const COMMAND: &[&str] = &["short", "long", "operands"];
const OPTION: &[&str] = &["means", "takes_value", "kind"];
const RULE: &[&str] = &["id", "action", "reason", "match", "tag", "ttl", "clause"];
const CLAUSE: &[&str] = &[
    "nodes", "flags", "ops", "fact", "index", "option", "kind", "tag", "agent", "cwd", "reading",
    "group", "value", "partial", "pattern", "absent",
];

/// A key that differs from one qwark knows only in its case.
///
/// The Go build reads `Absent` as `absent`. This one would pass over it, and a
/// clause that lost its `absent` means the opposite, so the file is refused.
pub(super) fn miscased(file: &toml::Table) -> Option<String> {
    let table = |value: &'_ toml::Value| value.as_table().cloned().unwrap_or_default();
    let each = |value: &toml::Value| -> Vec<toml::Table> {
        match value {
            toml::Value::Array(items) => items.iter().map(table).collect(),
            other => vec![table(other)],
        }
    };
    let named = |value: &toml::Value| -> Vec<toml::Table> {
        table(value).iter().map(|(_, v)| table(v)).collect()
    };
    let mut levels: Vec<(&[&str], toml::Table)> = vec![(TOP, file.clone())];
    for (key, value) in file {
        let found: Vec<(&[&str], toml::Table)> = match key.as_str() {
            "shell" => vec![(SHELL, table(value))],
            "declarations" => vec![(DECLARATIONS, table(value))],
            "group" => named(value).into_iter().map(|t| (GROUP, t)).collect(),
            "command" => named(value).into_iter().flat_map(command).collect(),
            "rule" => each(value).into_iter().flat_map(rule).collect(),
            _ => Vec::new(),
        };
        levels.extend(found);
    }
    levels
        .iter()
        .find_map(|(known, table)| odd_key(known, table))
}

fn command(table: toml::Table) -> Vec<(&'static [&'static str], toml::Table)> {
    let options = ["short", "long"].iter().filter_map(|k| table.get(*k));
    let options = options.filter_map(toml::Value::as_table);
    let options = options
        .flat_map(|t| t.values())
        .filter_map(toml::Value::as_table);
    let mut levels: Vec<_> = options.map(|t| (OPTION, t.clone())).collect();
    levels.push((COMMAND, table));
    levels
}

fn rule(table: toml::Table) -> Vec<(&'static [&'static str], toml::Table)> {
    let clauses = table.get("clause").and_then(toml::Value::as_array);
    let clauses = clauses
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table);
    let mut levels: Vec<_> = clauses.map(|t| (CLAUSE, t.clone())).collect();
    levels.push((RULE, table));
    levels
}

fn odd_key(known: &[&str], table: &toml::Table) -> Option<String> {
    let odd = |key: &&String| {
        !known.contains(&key.as_str()) && known.iter().any(|k| k.eq_ignore_ascii_case(key))
    };
    table.keys().find(odd).cloned()
}
