use velacord_sdk::{
   Trouble,
   app,
   build,
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Offer,
      Part,
      Pick,
      Slider,
   },
};

use crate::{
   Hook,
   State,
   design::{
      Area,
      BLUR_MOST,
      Behind,
      COLOR_LEAST,
      COLOR_MOST,
      CORNERS_MOST,
      Can,
      DIM_MOST,
      Design,
      PRESETS,
   },
};

pub const OWN: &str = "own";
const TINT_ABOUT: &str =
   "The color of the glass. Bright colors are darkened, so that text stays readable.";
const SOLID_ABOUT: &str = "On the left an area is clear, on the right nothing shines through.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Colored {
   Tint,
   Blend(usize),
}

struct ColorField {
   of:    Colored,
   shown: u32,
   node:  Node,
}

pub struct Window {
   look:    Node,
   behind:  Node,
   switch:  Node,
   place:   Node,
   inner:   Node,
   kind:    Behind,
   blend:   Vec<ColorField>,
   tint:    ColorField,
   sliders: Vec<(Hook, Node)>,
   extras:  [Extra; 2],
   _shown:  Shown,
}

struct Extra {
   place:    Node,
   inner:    Node,
   is_shown: bool,
}

impl Extra {
   fn below(card: &Node) -> Option<Self> {
      let place = build::column(0, Gap::None)?;
      card.put(&place, None);
      Some(Self {
         place,
         inner: build::column(0, Gap::Small)?,
         is_shown: false,
      })
   }

   fn show(&mut self, is_wanted: bool) {
      if is_wanted == self.is_shown {
         return;
      }
      self.is_shown = is_wanted;
      if is_wanted {
         self.place.put(&self.inner, None);
      } else {
         self.place.take(&self.inner);
      }
   }
}

const SLIDERS_BEHIND: [(Hook, &str); 3] = [
   (Hook::Blur, "Blur"),
   (Hook::Dim, "Darken"),
   (Hook::Color, "Color strength"),
];
const SLIDERS_OF_GLASS: [(Hook, &str); 3] = [
   (Hook::Corners, "Round corners"),
   (Hook::Light, "Light on the edges"),
   (Hook::Line, "Thin line around the glass"),
];
const SLIDERS_OF_LENS: [(Hook, &str); 2] = [
   (Hook::Soft, "Blur behind the glass"),
   (Hook::Bend, "Bend at the edges"),
];

fn warn(result: Result<(), Trouble>) {
   if let Err(why) = result {
      app::warn(&format!(
         "glass-ui: the window didn't change: {}",
         why.name()
      ));
   }
}

fn offer(value: &str, label: &str) -> Offer {
   Offer {
      value: value.to_owned(),
      label: label.to_owned(),
   }
}

fn looks_to_pick(design: &Design) -> Part {
   let preset = design.preset();
   let own = preset.is_none().then(|| offer(OWN, "Your own"));
   Part::Dropdown(Pick {
      offers: own
         .into_iter()
         .chain(PRESETS.iter().map(|preset| offer(preset.name, preset.name)))
         .collect(),
      chosen: Some(preset.map_or(OWN, |preset| preset.name).to_owned()),
   })
}

fn backgrounds(design: &Design, shows_desktop: bool) -> Part {
   Part::Dropdown(Pick {
      offers: Behind::ALL
         .into_iter()
         .filter(|behind| shows_desktop || !behind.is_desktop())
         .map(|behind| offer(behind.key(), behind.label()))
         .collect(),
      chosen: Some(design.behind().key().to_owned()),
   })
}

fn switch_look(on: bool) -> Part {
   build::face(
      if on {
         "Turn Glass Off"
      } else {
         "Turn Glass On"
      },
      if on {
         ButtonLook::Second
      } else {
         ButtonLook::Main
      },
      None,
   )
}

pub fn slider_of(design: &Design, hook: Hook) -> Option<Slider> {
   let [at, least, most] = match hook {
      Hook::Blur => [design.blur, 0.0, BLUR_MOST],
      Hook::Dim => [design.dim, 0.0, DIM_MOST],
      Hook::Color => [design.color, COLOR_LEAST, COLOR_MOST],
      Hook::Corners => [design.corners, 0.0, CORNERS_MOST],
      Hook::Soft => [design.soft, 0.0, BLUR_MOST],
      Hook::Bend => [design.bend, 0.0, 100.0],
      Hook::Light => [design.light, 0.0, 100.0],
      Hook::Line => [design.line, 0.0, 100.0],
      _ => {
         let area = hook.area()?;
         [design.solid(area), area.least(), 100.0]
      },
   };
   #[expect(clippy::cast_possible_truncation, reason = "small settings")]
   let [at, least, most] = [at, least, most].map(|value| value as f32);
   Some(Slider {
      at: at.round().clamp(least, most),
      least,
      most,
      step: 1.0,
      notches: Vec::new(),
   })
}

fn labelled(parent: &Node, label: &str, control: &Node) -> Option<()> {
   let group = build::column(0, Gap::Tiny)?;
   build::add(&group, build::text(label, Lettering::Label));
   group.put(control, None);
   parent.put(&group, None);
   Some(())
}

impl ColorField {
   fn new(design: &Design, of: Colored) -> Option<Self> {
      let shown = design.color_of(of);
      let node = build::field(
         Hook::of_color(of).into(),
         &format!("#{shown:06x}"),
         "#1e1f22",
         false,
      )?;
      Some(Self { of, shown, node })
   }

   fn follow(&mut self, design: &Design) {
      let color = design.color_of(self.of);
      if self.shown != color {
         self.shown = color;
         self.node.fill_in(&format!("#{color:06x}"));
      }
   }
}

fn inner_of(design: &Design, can: Can) -> Option<(Node, Vec<ColorField>)> {
   let inner = build::column(0, Gap::Small)?;
   let mut fields = Vec::new();
   let labels: &[&str] = match design.behind() {
      Behind::Gradient => &["Top left", "Middle", "Bottom right"],
      Behind::Color => &["Color"],
      _ => &[],
   };
   for (at, label) in labels.iter().enumerate() {
      let field = ColorField::new(design, Colored::Blend(at))?;
      labelled(&inner, label, &field.node)?;
      fields.push(field);
   }
   let about = match design.behind() {
      Behind::Discord if can.bend => {
         Some(
            "The theme you picked in Discord's settings under Appearance, like your Nitro colors. It follows when you change it there.",
         )
      },
      behind if !can.bend && !behind.is_desktop() => {
         Some("Your graphics card can't draw this background, so your desktop shines through.")
      },
      Behind::Wallpaper => Some("It sits exactly where it is on your desktop."),
      Behind::Picture => Some("The picture is copied to this PC only and never sent."),
      Behind::Clear => {
         Some("Nothing is blurred. If text gets hard to read, make the areas below more solid.")
      },
      Behind::Blurred => {
         Some(
            "A wallpaper, a picture or colors can also be blurred, darkened and bent at the edges.",
         )
      },
      Behind::Discord | Behind::Gradient | Behind::Color => None,
   };
   if let Some(about) = about {
      build::add(&inner, build::text(about, Lettering::Quiet));
   }
   build::add(
      &inner,
      build::button(
         Hook::Choose.into(),
         if matches!(design.behind(), Behind::Picture) {
            "Choose Another Picture"
         } else {
            "Choose a Picture"
         },
         ButtonLook::Second,
      ),
   );
   Some((inner, fields))
}

impl Window {
   pub fn open(state: &State) -> Option<Self> {
      let design = &state.design;
      let mut sliders = Vec::new();
      let mut slide = |card: &Node, label: &str, hook: Hook| {
         let node = build::node(hook.into(), &Part::Slider(slider_of(design, hook)?))?;
         labelled(card, label, &node)?;
         sliders.push((hook, node));
         Some(())
      };
      let root = build::column(Hook::Window.into(), Gap::Medium)?;
      let body = build::scroll()?;
      let page = build::column(0, Gap::Medium)?;

      let start = build::card(Some("Look"), None)?;
      let look = build::node(Hook::Look.into(), &looks_to_pick(design))?;
      start.put(&look, None);
      let quick = build::row(0, Gap::Small)?;
      build::add(
         &quick,
         build::button(Hook::Undo.into(), "Undo", ButtonLook::Second),
      );
      let switch = build::node(Hook::Switch.into(), &switch_look(state.on))?;
      quick.put(&switch, None);
      start.put(&quick, None);
      page.put(&start, None);

      let background = build::card(Some("Background"), None)?;
      let behind = build::node(
         Hook::Behind.into(),
         &backgrounds(design, state.can.show_desktop),
      )?;
      background.put(&behind, None);
      let place = build::column(0, Gap::None)?;
      let (inner, blend) = inner_of(design, state.can)?;
      place.put(&inner, None);
      background.put(&place, None);
      let of_background = Extra::below(&background)?;
      for (hook, label) in SLIDERS_BEHIND {
         slide(&of_background.inner, label, hook)?;
      }
      page.put(&background, None);

      let glass = build::card(Some("Glass"), None)?;
      let tint = ColorField::new(design, Colored::Tint)?;
      labelled(&glass, "Tint", &tint.node)?;
      build::add(&glass, build::text(TINT_ABOUT, Lettering::Quiet));
      for (hook, label) in SLIDERS_OF_GLASS {
         slide(&glass, label, hook)?;
      }
      let of_lens = Extra::below(&glass)?;
      for (hook, label) in SLIDERS_OF_LENS {
         slide(&of_lens.inner, label, hook)?;
      }
      let mut extras = [of_background, of_lens];
      for extra in &mut extras {
         extra.show(!design.shows_desktop(state.can));
      }
      page.put(&glass, None);

      let areas = build::card(Some("How solid each area is"), None)?;
      build::add(&areas, build::text(SOLID_ABOUT, Lettering::Quiet));
      for area in Area::ALL {
         slide(&areas, area.label(), Hook::of_area(area))?;
      }
      page.put(&areas, None);

      body.put(&page, None);
      root.put(&body, None);
      let dialog = Dialog {
         title:    "Glass UI".to_owned(),
         subtitle: Some("Every change shows right away".to_owned()),
         size:     DialogSize::Side,
      };
      let shown = screen::open_dialog(&dialog, &root, None)
         .inspect_err(|why| {
            app::warn(&format!("glass-ui: the window didn't open: {}", why.name()));
         })
         .ok()?;
      Some(Self {
         look,
         behind,
         switch,
         place,
         inner,
         kind: design.behind(),
         blend,
         tint,
         sliders,
         extras,
         _shown: shown,
      })
   }

   pub fn typed(&mut self, of: Colored, color: u32) {
      if let Some(field) = self
         .blend
         .iter_mut()
         .chain([&mut self.tint])
         .find(|field| field.of == of)
      {
         field.shown = color;
      }
   }

   pub fn follow(&mut self, state: &State, sliders: bool) {
      let design = &state.design;
      warn(self.look.change(&looks_to_pick(design)));
      warn(self.switch.change(&switch_look(state.on)));
      warn(
         self
            .behind
            .change(&backgrounds(design, state.can.show_desktop)),
      );
      if self.kind != design.behind()
         && let Some((inner, blend)) = inner_of(design, state.can)
      {
         self.place.take(&self.inner);
         self.place.put(&inner, None);
         self.inner = inner;
         self.blend = blend;
         self.kind = design.behind();
      }
      for extra in &mut self.extras {
         extra.show(!design.shows_desktop(state.can));
      }
      for field in self.blend.iter_mut().chain([&mut self.tint]) {
         field.follow(design);
      }
      if !sliders {
         return;
      }
      for (hook, node) in &self.sliders {
         if let Some(slider) = slider_of(design, *hook) {
            warn(node.change(&Part::Slider(slider)));
         }
      }
   }
}
