//! qwark, a parsing gate for Claude Code's Bash tool.
//!
//! It reads a proposed command the way a shell would, judges it against
//! declared rules and answers with a decision. What it cannot account for it
//! refuses.

pub mod audit;
pub mod cli;
pub mod command;
pub mod gate;
pub mod hook;
pub mod reach;
pub mod repo;
pub mod rules;
pub mod shell;
pub mod suite;
mod text;
