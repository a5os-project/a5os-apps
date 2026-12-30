//! What an agent may ask the desktop to do. Shared by Settings, Lumen, the
//! broker and its MCP server, so this crate stays free of GTK and D-Bus.
mod action;
mod catalog;
mod client;
mod error;
pub mod panels;
mod plan;
mod settings;

pub use action::{Action, MAX_ARGUMENTS, file_path, plain};
pub use catalog::{ActionId, Caller, Tier, scope_title, tools};
pub use client::{Client, PERSON, valid_request};
pub use error::{Code, Error, Result};
pub use plan::{
    MAX_STEPS, ReviewedStep, Step, StepDescription, StepResult, parse_plan, parse_reviewed,
};
pub use settings::{Change, Kind, SETTINGS, Setting, SettingValue};
