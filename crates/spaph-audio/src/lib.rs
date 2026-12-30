//! Audio I/O abstraction for spaph (cpal backend).
//!
//! Split into device/backend selection, the plugin audio graph, and the output stream;
//! the public API is re-exported here for callers.

mod device;
mod graph;
mod meter;
mod stream;
mod transport;

pub use device::*;
pub use graph::*;
pub use meter::*;
pub use stream::*;
pub use transport::*;
