//! Blur over a finished picture (`nouwall_core::blur`). The picture is drawn into
//! a texture first, then blurred along the rows and along the columns.

use nouwall_core::blur::{plan, Plan};

use super::gpu::{Gpu, Surface, Target, Texture};

pub struct Blur {
    plan: Plan,
    scene: (Texture, Target),
    rows: (Texture, Target),
}

impl Blur {
    /// Make `slot` fit a surface and the wanted blur, see `Adjust::blur`. It is
    /// empty when there is nothing to blur.
    pub fn fit(slot: &mut Option<Blur>, gpu: &Gpu, surface: (u32, u32), percent: f32) {
        let wanted = plan(surface, percent);
        if slot.as_ref().map(|b| b.plan) == wanted {
            return;
        }
        let make = |plan: Plan| Ok(Blur { plan, scene: gpu.canvas(plan.size)?, rows: gpu.canvas(plan.size)? });
        *slot = wanted.and_then(|p| make(p).inspect_err(|e: &windows::core::Error| log::warn!("no memory for the blur: {e}")).ok());
    }

    /// Where to draw the picture. It may have fewer pixels than the surface.
    pub fn target(&self) -> &Target {
        &self.scene.1
    }

    /// Blur what was drawn into `target` onto the surface.
    pub fn finish(&self, gpu: &Gpu, surface: &Surface) -> Result<(), String> {
        let (w, h) = self.plan.size;
        gpu.blur(&self.rows.1, &self.scene.0, &self.plan.taps, [1.0 / w as f32, 0.0])?;
        let out = surface.target().map_err(|e| e.to_string())?;
        gpu.blur(&out, &self.rows.0, &self.plan.taps, [0.0, 1.0 / h as f32])
    }
}
