//! The UI layer: view model, verify gate, receipts. The native window itself is
//! rendered by msm-app (egui); this crate stays headless-testable.

pub mod view;
pub mod apps;
pub mod verify;
pub mod appicon;

pub use view::*;
pub use verify::*;
