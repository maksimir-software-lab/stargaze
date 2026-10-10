//! Astronomical core of stargaze: time scales, reference frames, ephemerides,
//! catalog formats and satellite propagation. Free of any rendering concerns.

pub mod catalog;
pub mod frames;
pub mod ground_station;
pub mod minor_bodies;
pub mod moon;
pub mod rotation;
pub mod satellites;
pub mod solar_system;
pub mod time;
pub mod twilight;

pub use frames::{Observer, SkyOrientation};
pub use time::Epoch;
