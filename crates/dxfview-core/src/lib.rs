//! The parts of DXF Viewer that other programs can use: the DXF/DWG reader, the whole-computer
//! file index and search, part previews, the measuring view and the colour themes. DXF Viewer
//! itself is built on this crate, and Nestor Control uses it as its "Add parts" picker.

pub mod dxf;
pub mod geom;
pub mod measure;
pub mod pick;

#[cfg(feature = "desktop")]
pub mod assoc;
#[cfg(feature = "desktop")]
pub mod dwg;
#[cfg(feature = "desktop")]
pub mod fileops;
#[cfg(feature = "desktop")]
pub mod index;
#[cfg(feature = "desktop")]
pub mod paths;
#[cfg(feature = "desktop")]
pub mod picker;
#[cfg(feature = "desktop")]
pub mod search;
#[cfg(feature = "desktop")]
pub mod send;
#[cfg(feature = "desktop")]
pub mod theme;
#[cfg(feature = "desktop")]
pub mod thumbs;
#[cfg(feature = "desktop")]
pub mod viewer;
