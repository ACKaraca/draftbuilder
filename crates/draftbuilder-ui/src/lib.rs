//! The interface of DraftBuilder on the components of `arc-ui` and `arc-app`: the layout tabs of the
//! viewport ([`tabs`]) and the drawing of the current space, a layout as a sheet with its viewports
//! ([`sheet`]), the property panel ([`properties`]) and the plot preview ([`preview`]). The application wires them.

pub mod preview;
pub mod properties;
pub mod sheet;
pub mod sheet_set;
pub mod tabs;
