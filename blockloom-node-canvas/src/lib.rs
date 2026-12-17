//! A typed node canvas for editor graphs (study 048).
//!
//! The canvas owns the viewport, selection, the port a link starts from,
//! card placement, culling, hit testing and a keyboard cursor. It owns no
//! format, validation or undo: a [`CanvasDocument`] answers what the graph
//! is and takes or refuses each [`CanvasEdit`]. [`GraphDocument`] is the
//! document for plugin [`GraphDef`](blockloom_plugin_api::generation::GraphDef)
//! graphs. GPUI drawing lives in the editor; nothing here knows of it.
pub mod access;
pub mod canvas;
pub mod document;
pub mod layout;
pub mod model;
pub mod paint;
pub mod view;

pub use canvas::{Canvas, Cursor, Key, Mods, Outcome};
pub use document::GraphDocument;
pub use model::{
    Applied, CanvasDocument, CanvasEdit, Endpoint, GraphView, History, Link, Memo, NodeCard,
    NodeId, Problem, Side, Socket,
};
pub use paint::Frame;
pub use view::{Hit, Scene, Viewport};
