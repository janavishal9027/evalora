//! The design system. Screens are built from these parts and add only layout.

mod charts;
mod code_editor;
mod forms;
mod icons;
mod overlay;
mod parts;
mod whiteboard;

pub use charts::*;
pub use code_editor::*;
pub use forms::*;
pub use icons::*;
pub use overlay::*;
pub use parts::*;
pub use whiteboard::*;

use std::sync::atomic::{AtomicU32, Ordering};

use dioxus::prelude::*;

/// An element ID that is unique in the page and stable for the component.
pub fn use_id() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    use_hook(|| format!("e{}", NEXT.fetch_add(1, Ordering::Relaxed)))
}
