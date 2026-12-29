use velacord_sdk::{
   Trouble,
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   view::{
      Align,
      ButtonLook,
      Gap,
      InputLook,
      Lettering,
      Node,
      Part,
      Words,
   },
};

use crate::{
   library::{
      Library,
      NamedGif,
   },
   names::{
      LONGEST,
      problem,
      suggested,
      tidy,
   },
   parts::{
      button,
      column,
      field,
      picture,
      text,
   },
};

pub const WINDOW: u32 = 1;
pub const NAME: u32 = 2;
pub const SAVE: u32 = 3;
const WIDEST_PICTURE: u32 = 360;
const TALLEST_PICTURE: u32 = 180;
const WARNING_COLOR: u32 = 0x00F2_5F5C;

pub struct Naming {
   _mounted:       Shown,
   _root:          Node,
   hint:           Node,
   save:           Node,
   gif:            NamedGif,
   old_name:       Option<String>,
   typed:          String,
   pub library_at: Option<String>,
}

struct Verdict {
   line: String,
   fits: bool,
}

fn judge(typed: &str, old_name: Option<&str>, library: &Library) -> Verdict {
   let name = tidy(typed);
   match problem(&name, old_name, library) {
      Some(line) => Verdict { line, fits: false },
      None => {
         Verdict {
            line: format!("Write :{name}: in a message to send this GIF"),
            fits: true,
         }
      },
   }
}

fn hint(verdict: &Verdict) -> Part {
   Part::Words(Words {
      text:      verdict.line.clone(),
      lettering: Lettering::Quiet,
      color:     (!verdict.fits).then_some(WARNING_COLOR),
   })
}

fn save_button(verdict: &Verdict) -> Part {
   button("Save", ButtonLook::Main, !verdict.fits)
}

impl Naming {
   pub fn open(
      gif: NamedGif,
      library: &Library,
      library_at: Option<String>,
   ) -> Result<Self, Trouble> {
      let gif = if gif.name.is_empty() {
         library.with_link(&gif.url).cloned().unwrap_or(gif)
      } else {
         gif
      };
      let old_name = (!gif.name.is_empty()).then(|| gif.name.clone());
      let typed = old_name.clone().unwrap_or_else(|| suggested(&gif.url));
      let verdict = judge(&typed, old_name.as_deref(), library);

      let root = column(WINDOW, Gap::Medium, Align::Stretch)?;
      if let Some(preview) = picture(&gif, WIDEST_PICTURE, TALLEST_PICTURE)? {
         let middle = column(crate::parts::PLAIN, Gap::None, Align::Middle)?;
         middle.put(&preview, None);
         root.put(&middle, None);
      }
      root.put(&text("Name", Lettering::Label)?, None);
      let placeholder = format!("Up to {LONGEST} letters, digits, _ or -");
      root.put(&field(NAME, &typed, &placeholder, InputLook::Normal)?, None);
      let hint = Node::new(crate::parts::PLAIN, &hint(&verdict))?;
      root.put(&hint, None);
      let save = Node::new(SAVE, &save_button(&verdict))?;
      let title = old_name.as_ref().map_or_else(
         || "Name this GIF".to_owned(),
         |name| format!("Rename :{name}:"),
      );
      let mounted = screen::open_dialog(
         &Dialog {
            title,
            subtitle: None,
            size: DialogSize::Small,
         },
         &root,
         Some(&save),
      )?;
      Ok(Self {
         _mounted: mounted,
         _root: root,
         hint,
         save,
         gif,
         old_name,
         typed,
         library_at,
      })
   }

   pub fn type_name(&mut self, typed: String, library: &Library) -> Result<(), Trouble> {
      let verdict = judge(&typed, self.old_name.as_deref(), library);
      self.typed = typed;
      self.hint.change(&hint(&verdict))?;
      self.save.change(&save_button(&verdict))
   }

   pub fn save(&self, library: &mut Library) -> Result<String, String> {
      let name = tidy(&self.typed);
      let old_name = self.old_name.as_deref();
      if let Some(reason) = problem(&name, old_name, library) {
         return Err(reason);
      }
      let gif = NamedGif {
         name: name.clone(),
         ..self.gif.clone()
      };
      library.put(gif, old_name)?;
      Ok(name)
   }
}
