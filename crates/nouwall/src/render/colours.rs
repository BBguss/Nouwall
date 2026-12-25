//! Colours of a video. Its frames normally go from the decoder straight into the
//! surface. Only when the user changed the colours they go into a texture first,
//! and from there through the shader that pictures use.
//!
//! The Media Engine scales the frames itself and offers no colour controls, so
//! this cannot be done in the step it takes anyway.

use nouwall_core::Adjust;

use super::gpu::{Gpu, Surface, Target, Texture};

pub struct Colours {
    scene: (Texture, Target),
}

impl Colours {
    /// Make `slot` fit a surface and the wanted colours. It is empty, and costs
    /// nothing, when they stay as they are.
    pub fn fit(slot: &mut Option<Colours>, gpu: &Gpu, surface: (u32, u32), adjust: Adjust) {
        if !adjust.changes_colours() {
            *slot = None;
        } else if slot.as_ref().is_none_or(|c| c.scene.0.size() != surface) {
            *slot = None;
            let scene = gpu.canvas(surface).inspect_err(|e| log::warn!("no memory for the colours: {e}"));
            *slot = scene.ok().map(|scene| Colours { scene });
        }
    }

    /// Where the frame goes instead of the surface, which has the same size.
    pub fn scene(&self) -> (&Texture, &Target) {
        (&self.scene.0, &self.scene.1)
    }

    /// Put the frame on the surface with its colours changed.
    pub fn finish(&self, gpu: &Gpu, surface: &Surface, adjust: Adjust) -> Result<(), String> {
        let out = surface.target().map_err(|e| e.to_string())?;
        gpu.draw_pictures(&out, (&self.scene.0, [0.0, 0.0, 1.0, 1.0]), None, 0.0, adjust.uniform())
    }
}
