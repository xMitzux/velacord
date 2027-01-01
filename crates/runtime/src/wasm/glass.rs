use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::api::glass::{
      Host,
      Lens,
      LookTrouble,
      Pane,
      Sight,
   },
   looks::{
      Look,
      picture_file,
   },
};
use crate::Glass;

const MOST_SOFT: f32 = 60.0;
const MOST_COLOR: f32 = 3.0;

fn at_most(value: f32, most: f32) -> f32 {
   if value.is_finite() {
      value.clamp(0.0, most)
   } else {
      0.0
   }
}

fn share(value: f32) -> f32 {
   at_most(value, 1.0)
}

impl Guest {
   fn lens(&self, lens: &Lens) -> Result<crate::Lens, LookTrouble> {
      let picture = lens
         .picture
         .as_deref()
         .map(|name| picture_file(&self.plugin.files(), name))
         .transpose()?;
      Ok(crate::Lens {
         picture,
         bend: share(lens.bend),
         light: share(lens.light),
         saturation: at_most(lens.saturation, MOST_COLOR),
         dim: share(lens.dim),
         blur: at_most(lens.blur, MOST_SOFT),
         soft: at_most(lens.soft, MOST_SOFT),
         shadow: share(lens.shadow),
      })
   }
}

impl Host for Guest {
   fn glaze(&mut self, pane: Pane) -> Result<Resource<Look>, LookTrouble> {
      let lens = pane.lens.as_ref().map(|lens| self.lens(lens)).transpose()?;
      self.wear_look(&crate::Look::Glass(Glass {
         sight: match pane.sight {
            Sight::Hidden => crate::Sight::Hidden,
            Sight::Clear => crate::Sight::Clear,
            Sight::Soft => crate::Sight::Soft,
            Sight::Frosted => crate::Sight::Frosted,
         },
         rim: share(pane.rim),
         sheen: share(pane.sheen),
         shine: share(pane.shine),
         lens,
      }))
   }

   fn shows_desktop(&mut self) -> bool {
      crate::platform().is_some_and(crate::Platform::shows_desktop)
   }

   fn bends(&mut self) -> bool {
      crate::platform().is_some_and(crate::Platform::bends)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn wishes_stay_in_a_sensible_range() {
      let shares = [-1.0, 0.25, 7.0, f32::NAN].map(share);
      assert_eq!(shares, [0.0, 0.25, 1.0, 0.0]);
      assert_eq!([90.0, 12.0].map(|soft| at_most(soft, MOST_SOFT)), [
         60.0, 12.0
      ]);
   }
}
