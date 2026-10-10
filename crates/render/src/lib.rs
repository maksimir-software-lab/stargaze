//! WebGPU renderer for the sky.
//!
//! Everything is drawn into a linear HDR target with physically motivated
//! point spread functions, then tone mapped onto the presentation surface.

mod picking;
mod renderer;
mod textures;
mod uniforms;

pub use picking::{PickCandidate, PickRequest, PickResult};
pub use renderer::{
    Frame, OrbitScene, RenderError, RenderOutcome, SkyRenderer, StaticAssets, scene_size,
};
pub use textures::TextureSlot;
pub use uniforms::{
    BodyAppearance, BodyInstance, BodyKind, GlobeUniforms, LineSegment, OrbitPoint, OrbitUniforms,
    SkyFlags, SkyUniforms, SurfaceTexture,
};
