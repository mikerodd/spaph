mod app;
mod audio;
mod backing;
mod catalog;
mod command;
mod console;
mod dispatch;
mod grammar;
mod help;
mod midi;
mod plugin;
#[cfg(feature = "web")]
mod rig;
mod scene;
mod session;
mod state;
#[cfg(feature = "web")]
mod web;

pub(crate) use app::*;
use audio::*;
use backing::*;
use catalog::*;
use clap::{Parser, ValueEnum};
use command::*;
use console::*;
use dispatch::*;
pub(crate) use midi::*;
use plugin::*;
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;
pub(crate) use scene::*;
pub(crate) use session::*;
use spaph_config::{Config, Overrides, ScriptLine};
use spaph_midi::{self, MidiEvent};
use spaph_midi_router::{MidiRouter, RouteFilter, midi_matches};
use spaph_types::MidiEventFilter;
use spaph_types::Result;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Binary entry point: delegates to the CLI application.
pub fn main() {
    app::run_main();
}
