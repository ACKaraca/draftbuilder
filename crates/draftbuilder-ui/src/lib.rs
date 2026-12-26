//! The interface of DraftBuilder on the components of `arc-ui` and `arc-app`: the layout tabs of the
//! viewport ([`tabs`]) and the drawing of the current space, a layout as a sheet with its viewports
//! ([`sheet`]), and the property panel ([`properties`]). The application wires them.

pub mod properties;
pub mod sheet;
pub mod tabs;
