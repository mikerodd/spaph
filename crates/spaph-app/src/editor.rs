//! Editor-window effects requested by application use cases.
//!
//! `spaph-app` never opens windows: it returns an action and the interface layer
//! (which owns the console thread and the editor registry) applies it.

/// What the interface layer should do with a plugin editor window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorAction {
    /// Leave the window as it is.
    None,
    /// Open (or focus) the editor of plugin `id`.
    Open(u32),
    /// Close the editor of plugin `id`.
    Close(u32),
}
