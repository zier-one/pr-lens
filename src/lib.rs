pub mod cli;
pub mod codex_cli;
pub mod config;
pub mod diff;
pub mod gitea;
pub mod git;
pub mod logging;
pub mod output;
pub mod pr_url;
pub mod prompts;
pub mod render;

pub use crate::error::{Error, Result};

mod error;
