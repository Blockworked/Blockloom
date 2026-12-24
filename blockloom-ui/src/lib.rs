//! The interface core: lays a game's screens out with Taffy and shapes their
//! words with Parley, the same on the desktop player, the designer and the
//! web, with no renderer attached.

pub mod a11y;
pub mod anim;
pub mod bind;
pub mod edit;
pub mod frame;
pub mod input;
pub mod layout;
pub mod paint;
pub mod play;
pub mod style;
pub mod text;
pub mod touch;
pub mod tree;
pub mod widget;

pub use accesskit;
pub use anim::Motion;
pub use bind::{Bindings, Bound};
pub use edit::TextEdit;
pub use frame::{Draw, DrawList, Look, Shadow, Span};
pub use input::{Boxes, Button, Fired, Pointer};
pub use layout::{Frame, Interface, Local, Part, Parts, Placed, Viewport, aabb};
pub use play::{Act, Around, Player};
pub use text::{Block, Fonts, Run, Segment};
pub use tree::{Node, Screen};
pub use widget::Widget;
