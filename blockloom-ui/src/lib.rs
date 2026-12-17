//! The interface core: lays a game's screens out with Taffy and shapes their
//! words with Parley, the same on the desktop player, the designer and the
//! web, with no renderer attached.

pub mod bind;
pub mod frame;
pub mod input;
pub mod layout;
pub mod paint;
pub mod style;
pub mod text;
pub mod tree;
pub mod widget;

pub use bind::{Bindings, Bound};
pub use frame::{Draw, DrawList, Look, Shadow};
pub use input::{Boxes, Button, Fired, Pointer};
pub use layout::{Frame, Interface, Part, Parts, Placed, Viewport, aabb};
pub use text::{Block, Fonts, Run, Segment};
pub use tree::{Node, Screen};
pub use widget::Widget;
