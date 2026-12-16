//! The parts of DXF Viewer that other programs can use: the DXF/DWG reader, the whole-computer
//! file index and search, part previews, the measuring view and the colour themes. DXF Viewer
//! itself is built on this crate, and Nestor Control uses it as its "Add parts" picker.

pub mod assoc;
pub mod dwg;
pub mod dxf;
pub mod fileops;
pub mod geom;
pub mod index;
pub mod measure;
pub mod paths;
pub mod picker;
pub mod search;
pub mod send;
pub mod theme;
pub mod viewer;
pub mod thumbs;
