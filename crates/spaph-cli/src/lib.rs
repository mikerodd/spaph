mod app;
mod audio;
mod backing;
mod catalog;
mod command;
mod console;
mod dispatch;
mod grammar;
mod help;
mod plugin;
mod midi;
mod session;
mod scene;
mod services;
mod state;
#[cfg(feature = "web")]
mod web;

use clap::{Parser, ValueEnum};
use audio::*;
use backing::*;
use plugin::*;
use catalog::*;
use command::*;
use console::*;
use dispatch::*;
pub(crate) use app::*;
pub(crate) use midi::*;
pub(crate) use session::*;
pub(crate) use scene::*;
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;
use spaph_config::{Config, Overrides, ScriptLine};
use spaph_core::PluginIdentity;
use spaph_midi::{self, MidiEvent};
use spaph_midi_router::{
    ConnectError, Connected, MidiRouter, RouteFilter, RouteSpec, midi_matches,
};
use spaph_types::MidiEventFilter;
use spaph_types::{Result, SpaphError};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Binary entry point: delegates to the CLI application.
pub fn main() {
    app::run_main();
}
