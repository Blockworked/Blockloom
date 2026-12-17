//! The interface core: lays a game's screens out with Taffy and shapes their
//! words with Parley, the same on the desktop player, the designer and the
//! web, with no renderer attached.

pub mod bind;
pub mod layout;
pub mod style;
pub mod text;
pub mod widget;

pub use bind::{Bindings, Bound};
pub use layout::{Frame, Interface, Placed, Viewport, aabb};
pub use text::{Block, Fonts, Run};
pub use widget::Widget;
