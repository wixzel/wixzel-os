//! Wixzel Files: what the window shows and does, kept apart from the window
//! so it can be tested against a temporary folder.
//!
//! - [`ops`]: listing, copy, move, rename, and the freedesktop Trash with undo
//! - [`places`]: Home and its well-known folders, and Recent
//! - [`drives`]: removable drives from the mount table, their space, eject
//! - [`apps`]: the default app for a file (mimeapps.list) and opening it
//! - [`format`]: sizes and dates as the window writes them
//! - [`agent`]: "Open in <agent>": the default agent's name and its command

pub mod agent;
pub mod apps;
pub mod drives;
pub mod format;
pub mod ops;
pub mod places;
