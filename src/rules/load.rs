//! Reading rule files and folding them into one set.
//!
//! Everything that can be wrong with one is fatal. A gate that turns permissive
//! when its own configuration is broken reports success and guards nothing.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use super::policy::ShellPolicy;
use super::shape::{Declarations, File, RawGroup, RawRule, miscased};
use super::validate::{Group, Rule};
use crate::command::Declaration;
use crate::reach::{clean, resolve};
use crate::text::{quote, system};

/// How much of the hash names a rule set. It tells records made under
/// different policies apart, and defends against nobody.
const DIGEST_LENGTH: usize = 16;

/// What kind of thing is wrong with a rule set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// No path was given.
    NoRuleFiles,
    /// The paths given hold no rule file.
    NoRulesFound,
    /// A file could not be read, or does not have the shape of one.
    Unreadable,
    /// A file is not TOML.
    Syntax,
    /// Two files create one definition.
    Redefined,
    /// Two rules share an id.
    DuplicateRule,
    /// A rule's action is not one.
    UnknownAction,
    /// A rule has no clauses.
    NoClauses,
    /// A rule combines its clauses in a way there is not.
    UnknownMatch,
    /// A rule that permits needs only one of its clauses.
    AnyWidens,
    /// The default verdict is not one.
    UnknownDefault,
    /// A clause names a group nothing declares.
    UnknownGroup,
    /// A group has no members.
    EmptyGroup,
    /// A clause says nothing.
    ClauseEmpty,
    /// A tagging rule names no tag.
    TagMissing,
    /// A clause names a node type nothing maps to.
    UnknownNode,
    /// A clause names a flag there is not.
    UnknownFlag,
    /// A group compares in a way groups cannot.
    GroupMatch,
    /// A clause names a relative working directory.
    RelativeCwd,
    /// A clause's comparison, reading or index cannot be used.
    Clause,
}

impl Problem {
    const fn text(self) -> &'static str {
        match self {
            Self::NoRuleFiles => "no rule files given",
            Self::NoRulesFound => "no rule files found",
            Self::Unreadable => "rule file could not be read",
            Self::Syntax => "rule file is not valid TOML",
            Self::Redefined => "definition already created by another file",
            Self::DuplicateRule => "rule id already used",
            Self::UnknownAction => "not an action",
            Self::NoClauses => "rule states no clauses",
            Self::UnknownMatch => "match is all or any, nothing else",
            Self::AnyWidens => "match any on an action that widens",
            Self::UnknownDefault => "default is allow or deny, nothing else",
            Self::UnknownGroup => "clause names a group nothing declares",
            Self::EmptyGroup => "group has no members",
            Self::ClauseEmpty => "clause selects nothing",
            Self::TagMissing => "rule tags nothing",
            Self::UnknownNode => "clause names a node type the parser does not have",
            Self::UnknownFlag => "clause names a statement flag that does not exist",
            Self::GroupMatch => "a group compares by value or partial, nothing else",
            Self::RelativeCwd => "clause names a working directory that is not absolute",
            Self::Clause => "",
        }
    }
}

/// Why a rule set will not load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError {
    /// What kind of thing is wrong.
    pub problem: Problem,
    /// Where, and the text of it.
    pub detail: String,
}

impl LoadError {
    pub(super) fn new(problem: Problem, detail: impl Into<String>) -> Self {
        Self {
            problem,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (text, detail) = (self.problem.text(), self.detail.as_str());
        match (text, detail) {
            ("", detail) => write!(f, "{detail}"),
            (text, "") => write!(f, "{text}"),
            (text, detail) if self.problem == Problem::NoRulesFound => {
                write!(f, "{text} in {detail}")
            }
            (text, detail) => write!(f, "{text}: {detail}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// Every rule file's contents, merged and checked.
#[derive(Debug, Default)]
pub struct Set {
    /// The set's identity by content, so a record says which policy made it.
    /// The same rules anywhere hash the same: equal digests, equal policy.
    pub digest: String,
    /// The shells permitted.
    pub shell: ShellPolicy,
    /// Named sets of values.
    pub groups: BTreeMap<String, Group>,
    /// What each described command's options mean.
    pub commands: BTreeMap<String, Declaration>,
    /// The rules, in the order read.
    pub rules: Vec<Rule>,
    pub(super) declarations: Declarations,
}

/// The set while files are still being folded in. A definition belongs to the
/// file that created it, and a second file creating it is an error and never an
/// order of precedence.
#[derive(Default)]
struct Merging {
    shell: ShellPolicy,
    declarations: Declarations,
    groups: BTreeMap<String, RawGroup>,
    commands: BTreeMap<String, Declaration>,
    rules: Vec<RawRule>,
    owners: HashMap<String, PathBuf>,
}

impl Set {
    /// Reads every rule file named. A directory contributes each `.toml` file
    /// directly in it, in order of name.
    ///
    /// # Errors
    ///
    /// When anything at all is wrong with any of them.
    pub fn load(paths: &[String]) -> Result<Self, LoadError> {
        if paths.is_empty() {
            return Err(LoadError::new(Problem::NoRuleFiles, ""));
        }
        let files = expand(paths)?;
        if files.is_empty() {
            return Err(LoadError::new(Problem::NoRulesFound, paths.join(", ")));
        }
        let mut sum = Sha256::new();
        let mut merging = Merging::default();
        for path in files {
            let content = std::fs::read(&path).map_err(|why| {
                let detail = format!("hashing {}: {}", path.display(), system(&why));
                LoadError::new(Problem::Unreadable, detail)
            })?;
            sum.update(format!("{}\n", content.len()));
            sum.update(&content);
            let file = read(&path, &content)?;
            merging.merge(&path, file)?;
        }
        let mut digest = String::new();
        for byte in sum.finalize().iter().take(DIGEST_LENGTH / 2) {
            let _ = write!(digest, "{byte:02x}");
        }
        merging.checked(digest)
    }

    /// Whether an undeclared command is refused.
    pub(super) fn requires_declarations(&self) -> bool {
        self.declarations.required.unwrap_or(true)
    }

    /// Whether a word no declaration accounts for is refused.
    pub(super) fn requires_accounting(&self) -> bool {
        self.declarations.accounted.unwrap_or(true)
    }

    /// Whether a command no rule decided is allowed.
    pub(super) fn allows_undecided(&self) -> bool {
        self.declarations.default == "allow"
    }
}

impl Merging {
    fn merge(&mut self, path: &Path, file: File) -> Result<(), LoadError> {
        if let Some(shell) = file.shell {
            self.claim(path, "shell", "the permitted shells")?;
            self.shell = shell;
        }
        if let Some(declarations) = file.declarations {
            self.claim(path, "declarations", "whether declarations are required")?;
            self.declarations = declarations;
        }
        for (name, group) in file.group {
            self.claim(path, &format!("group:{name}"), &format!("group {name}"))?;
            self.groups.insert(name, group);
        }
        for (name, declaration) in file.command {
            self.claim(path, &format!("command:{name}"), &format!("command {name}"))?;
            self.commands.insert(name, declaration);
        }
        self.rules.extend(file.rule);
        Ok(())
    }

    fn claim(&mut self, path: &Path, key: &str, described: &str) -> Result<(), LoadError> {
        if let Some(owner) = self.owners.get(key) {
            let (owner, path) = (owner.display(), path.display());
            let detail = format!("{described} is declared in {owner} and again in {path}");
            return Err(LoadError::new(Problem::Redefined, detail));
        }
        self.owners.insert(key.to_owned(), path.to_owned());
        Ok(())
    }

    fn checked(self, digest: String) -> Result<Set, LoadError> {
        let groups = self.groups.into_iter().map(|(name, raw)| {
            let group = Group::checked(&name, raw)?;
            Ok((name, group))
        });
        let groups = groups.collect::<Result<BTreeMap<_, _>, LoadError>>()?;

        let default = self.declarations.default.as_str();
        if !matches!(default, "" | "allow" | "deny") {
            return Err(LoadError::new(Problem::UnknownDefault, quote(default)));
        }
        let mut rules: Vec<Rule> = Vec::new();
        for raw in self.rules {
            if rules.iter().any(|r| r.id == raw.id) {
                return Err(LoadError::new(Problem::DuplicateRule, raw.id));
            }
            rules.push(Rule::checked(raw, &groups)?);
        }
        Ok(Set {
            digest,
            shell: self.shell,
            groups,
            commands: self.commands,
            rules,
            declarations: self.declarations,
        })
    }
}

/// The files to read, from the paths given.
fn expand(paths: &[String]) -> Result<Vec<PathBuf>, LoadError> {
    let mut files = Vec::new();
    for path in paths {
        let unreadable = |doing: &str, why: &std::io::Error| {
            let detail = format!("{path}: {doing} {path}: {}", system(why));
            LoadError::new(Problem::Unreadable, detail)
        };
        let found = std::fs::metadata(path).map_err(|why| unreadable("stat", &why))?;
        if !found.is_dir() {
            files.push(PathBuf::from(path));
            continue;
        }
        let mut inside = Vec::new();
        for entry in std::fs::read_dir(path).map_err(|why| unreadable("open", &why))? {
            let entry = entry.map_err(|why| unreadable("read", &why))?;
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            let is_rules = entry.file_name().as_encoded_bytes().ends_with(b".toml");
            if is_rules && !is_dir {
                inside.push(clean(Path::new(path)).join(entry.file_name()));
            }
        }
        inside.sort();
        files.extend(inside);
    }
    Ok(files)
}

fn read(path: &Path, content: &[u8]) -> Result<File, LoadError> {
    let named = path.display();
    let unreadable = |why: &str| LoadError::new(Problem::Unreadable, format!("{named}: {why}"));
    let syntax = |why: &str| LoadError::new(Problem::Syntax, format!("{named}:\n{why}"));

    let text = std::str::from_utf8(content).map_err(|why| syntax(&why.to_string()))?;
    let table: toml::Table = toml::from_str(text).map_err(|why| syntax(&why.to_string()))?;
    if let Some(key) = miscased(&table) {
        let why = format!("the key {} is not written in lower case", quote(&key));
        return Err(unreadable(&why));
    }
    let mut file: File = toml::from_str(text).map_err(|why| unreadable(&why.to_string()))?;
    for (name, group) in &mut file.group {
        resolve_home(name, group).map_err(|why| unreadable(&why))?;
    }
    Ok(file)
}

/// Puts the running user's home in place of a leading `~/` in a member.
///
/// This is qwark's own configuration and not a word of the command, which is
/// never expanded. A home that is missing, relative or the root is refused:
/// each would make a member match far more, or far less, than it was written to.
fn resolve_home(name: &str, group: &mut RawGroup) -> Result<(), String> {
    for member in &mut group.members {
        let Some(rest) = member.strip_prefix("~/") else {
            continue;
        };
        let home = usable_home()
            .map_err(|why| format!("group {} member {}: {why}", quote(name), quote(member)))?;
        *member = clean(&Path::new(&home).join(rest.trim_start_matches('/')))
            .to_string_lossy()
            .into_owned();
    }
    Ok(())
}

fn usable_home() -> Result<String, String> {
    let home = std::env::var("HOME").unwrap_or_default();
    if home.is_empty() {
        return Err("needs a home directory and none was found: $HOME is not defined".to_owned());
    }
    if !Path::new(&home).is_absolute() {
        return Err(format!("home directory is not absolute: {}", quote(&home)));
    }
    if clean(Path::new(&home)) == Path::new("/") {
        let why = "home directory is the root, which widens every ~/ member";
        return Err(format!("{why}: {}", quote(&home)));
    }
    Ok(home)
}

/// What a group's whole-path members resolve to, where that differs from how
/// they were written, so that a member naming a link guards the file behind it.
/// A trailing separator is kept: it stops `/x/hooks/` matching `/x/hooksmith`.
pub(super) fn resolve_links(members: &[String]) -> Vec<String> {
    let absolute = members.iter().filter(|m| Path::new(m).is_absolute());
    let resolved = absolute.map(|member| {
        let found = resolve(&clean(Path::new(member)));
        let mut found = found.to_string_lossy().into_owned();
        if member.ends_with('/') {
            found.push('/');
        }
        found
    });
    resolved.filter(|found| !members.contains(found)).collect()
}
