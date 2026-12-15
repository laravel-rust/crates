//! Recording: the layer that sees what the application does, and what it keeps in memory
//! until the next write.

pub(crate) mod buffer;
pub(crate) mod histogram;
pub(crate) mod ids;
pub(crate) mod layer;
pub(crate) mod model;
pub(crate) mod process;
pub(crate) mod trace;
pub(crate) mod visit;
