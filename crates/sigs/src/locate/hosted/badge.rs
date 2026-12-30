use std::collections::BTreeMap;

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Line,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
      passes,
   },
   locate::{
      hosted::inlines,
      parts::Element,
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct BadgeWithText {
   pub element:    Element,
   pub background: usize,
}

struct Use<'ix> {
   page: Func<'ix>,
   body: Body,
   end:  usize,
}

impl<'ix> Use<'ix> {
   fn all(ix: &'ix CodeMap<'ix>, func: usize) -> Found<Vec<Self>> {
      let pages = ix.func(func)?.plain_callers();
      let uses = pages.iter().filter_map(|page| {
         let body = page.flat_body();
         let end = body
            .lines()
            .position(|line| line.op().callee() == Some(func))?;
         Some(Self {
            page: *page,
            body,
            end,
         })
      });
      Ok(uses.collect())
   }

   fn setup(&self) -> impl Iterator<Item = Line<'_>> {
      let before = self.body.lines().take(self.end);
      let from = before.clone().rposition(|line| flow::calls(line.step));
      before.skip(from.map_or(0, |at| at + 1))
   }

   fn badge(&self, reg: Reg) -> Option<isize> {
      match self.body.line(self.end)?.reg(reg) {
         Val::Stack(at) => Some(at),
         _ => None,
      }
   }

   fn is_inlined(&self, badge: Reg) -> bool {
      let Some(badge) = self.badge(badge) else {
         return false;
      };
      let tags = self.setup().filter(|line| {
         let store = line.op().store().filter(|(_, place)| place.size == 4);
         store.is_some_and(|(value, place)| {
            line.number(value) == Some(0) && line.on_stack(place).is_some_and(|at| at >= badge)
         })
      });
      tags.count() >= 2
   }

   fn colored(&self, badge: Reg, colors: [usize; 2]) -> Option<usize> {
      const TAG: isize = 4;
      let badge = self.badge(badge)?;
      let mut set = Vec::new();
      for line in self.setup() {
         for (value, place) in line.op().stores() {
            let Some(at) = line.on_stack(place).map(|at| at - badge) else {
               continue;
            };
            for color in colors {
               let tag = isize::try_from(color).ok()?;
               if at >= tag + TAG || at + isize::from(place.size) <= tag {
                  continue;
               }
               match line.number(value) {
                  _ if at != tag || place.size != 4 => return None,
                  Some(0) => {},
                  Some(1) => set.push(color),
                  _ => return None,
               }
            }
         }
      }
      set.into_iter().lone()
   }
}

pub fn badge_with_text(ix: &CodeMap<'_>) -> Found<Option<BadgeWithText>> {
   let badge = ix.isa.takes_after_slot(0)?;
   let into_any = into_any(ix)?;
   let uses = Use::all(ix, into_any)?;
   let before = uses.iter().flat_map(|used| &used.body.steps[..used.end]);
   let called = before.filter_map(|step| step.op.callee()).settled();
   let mut news = BTreeMap::new();
   for func in called.iter().filter_map(|&callee| ix.func(callee).ok()) {
      find_news(ix, &func, 1, &mut news);
   }
   if news.is_empty() && uses.iter().any(|used| used.is_inlined(badge)) {
      return Ok(None);
   }
   let (new, layout) = news.into_iter().single("TextBadge::new")?;
   let colors = uses
      .iter()
      .filter_map(|used| used.colored(badge, layout.colors));
   let mut colors = colors.collect::<Vec<_>>();
   if colors.is_empty() {
      let child = ix.isa.takes_after_slot(1)?;
      for used in uses
         .iter()
         .filter(|used| passes(ix.isa, &used.page.plain_steps(), child, into_any, badge))
      {
         let through = Use::all(ix, used.page.start)?;
         colors.extend(
            through
               .iter()
               .filter_map(|used| used.colored(child, layout.colors)),
         );
      }
   }
   let background = colors.into_iter().agreed("TextBadge background")?;
   if layout.colors.iter().all(|&color| color == background) {
      return Err("the colors of a TextBadge share bytes".to_owned());
   }
   Ok(Some(BadgeWithText {
      element: Element {
         make:   new,
         finish: into_any,
         bytes:  layout.bytes,
      },
      background,
   }))
}

fn into_any(ix: &CodeMap<'_>) -> Found<usize> {
   const NAMES: [&[u8]; 2] = [
      b"leyline::badge::native::TextBadge",
      b"mana_html::badge::native::TextBadge",
   ];
   let texts = NAMES.map(|name| ix.text(name)).concat();
   let users = ix.funcs(texts.iter().flat_map(|&text| ix.uses(text)));
   let users = users.filter(|func| {
      let body = func.flat_body();
      texts.iter().any(|&text| inlines(&body, text))
   });
   Ok(users.one("TextBadge::into_any_element")?.start)
}

fn find_news(ix: &CodeMap<'_>, func: &Func<'_>, depth: usize, news: &mut BTreeMap<usize, Layout>) {
   if let Some(layout) = Layout::built_by(ix, func) {
      news.insert(func.start, layout);
   } else if depth > 0 {
      for inner in func.callees() {
         find_news(ix, &inner, depth - 1, news);
      }
   }
}

#[derive(Clone, Copy, Debug)]
struct Layout {
   bytes:  usize,
   colors: [usize; 2],
}

struct Field {
   at:     usize,
   size:   usize,
   value:  Option<u64>,
   copied: Option<usize>,
}

impl Layout {
   fn built_by(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<Self> {
      const LEAF: usize = 24;
      const TEXT_THAT_IS_SHARED: usize = 24;
      let steps = func.plain_steps();
      let returns = steps.iter().any(|step| step.op == Op::Ret);
      if steps.len() > LEAF || steps.iter().any(flow::calls) || !returns {
         return None;
      }
      let fields = Self::fields(ix, steps)?;
      let tags = fields
         .iter()
         .filter(|field| field.size == 4 && field.value == Some(0));
      let tags = tags.map(|field| field.at).collect::<Vec<_>>();
      let [first, second] = tags[..] else {
         return None;
      };
      let corners = fields.iter().filter(|field| field.size == 1).lone()?;
      let copied = fields
         .iter()
         .filter_map(|field| Some((field, field.copied?)));
      let text = copied
         .clone()
         .map(|(field, from)| field.at.checked_sub(from));
      let text = text.alike("text of a TextBadge").ok()?;
      let corner = u8::try_from(corners.value?).ok();
      let copied = copied.map(|(field, from)| from + field.size).max()?;
      let end = fields.iter().map(|field| field.at + field.size).max()?;
      let is_badge = copied <= TEXT_THAT_IS_SHARED && text.is_some() && corner.is_some();
      is_badge.then_some(Self {
         bytes:  end.next_multiple_of(8),
         colors: [first.min(second), first.max(second)],
      })
   }

   fn fields(ix: &CodeMap<'_>, steps: Vec<Step>) -> Option<Vec<Field>> {
      const TEXT: isize = 1 << 20;
      let given = [(ix.isa.slot()?, 0), (ix.isa.slot_arg(0)?, TEXT)];
      let body = Body::given(ix, steps, &given);
      let mut fields = Vec::new();
      for line in body.lines() {
         let cleared = ix.cleared(line.step).map(|place| (Value::Imm(0), place));
         for (value, place) in line.op().store().into_iter().chain(cleared) {
            let Some(at) = line.in_given(place).filter(|&at| at < TEXT / 2) else {
               continue;
            };
            let from = match line.value(value).read_from_given() {
               Some((from, 0)) => usize::try_from(from - TEXT).ok(),
               _ => None,
            };
            fields.push(Field {
               at:     usize::try_from(at).ok()?,
               size:   usize::from(place.size),
               value:  line.number(value),
               copied: from,
            });
         }
      }
      Some(fields)
   }
}
