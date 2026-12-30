use std::collections::HashMap;

use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Line,
      Native,
      Op,
      Place,
      Value,
      flow::{
         self,
         Val,
      },
   },
   layout::{
      BOX_SPACE,
      SCRATCH_BYTES,
   },
   locate::{
      channel::inline_move,
      gpui::Gpui,
      parts::Boxed,
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct GpuiLayout {
   pub div:    ShapeOfDiv,
   pub switch: ShapeOfSwitch,
   pub button: ShapeOfButton,
   pub style:  StylePlaces,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ShapeOfDiv {
   pub bytes:         usize,
   pub children:      usize,
   pub interactivity: Boxed,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ShapeOfSwitch {
   pub label:   usize,
   pub about:   usize,
   pub changed: usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ShapeOfButton {
   pub clicked: usize,
   pub look:    usize,
   pub scale:   usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct StylePlaces {
   pub bytes:      usize,
   pub text:       TextStyle,
   pub flex:       FlexStyle,
   pub overflow:   Overflow,
   pub border:     Border,
   pub display:    usize,
   pub position:   usize,
   pub inset:      [usize; 4],
   pub margin:     [usize; 4],
   pub padding:    [usize; 4],
   pub size:       [usize; 2],
   pub min_size:   [usize; 2],
   pub max_size:   [usize; 2],
   pub background: usize,
   pub opacity:    usize,
   pub cursor:     usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct TextStyle {
   pub family:         usize,
   pub size:           usize,
   pub height_of_line: usize,
   pub weight:         Option<usize>,
   pub slant:          Option<usize>,
   pub color:          usize,
   pub wrap:           usize,
   pub underline:      Option<LineOfText>,
   pub strike:         Option<LineOfText>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LineOfText {
   pub start:     usize,
   pub color:     usize,
   pub thickness: usize,
   pub wave:      Option<usize>,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct FlexStyle {
   pub direction: usize,
   pub wrap:      usize,
   pub shrink:    usize,
   pub align:     usize,
   pub justify:   usize,
   pub gap:       [usize; 2],
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Overflow {
   pub x:        usize,
   pub y:        usize,
   pub one_axis: Option<usize>,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Border {
   pub widths:  [usize; 4],
   pub corners: [usize; 4],
   pub color:   usize,
}

const COLOR: usize = 20;
const LENGTH: usize = 8;
const STRING: usize = 24;
const RC_DYN: usize = 16;

impl LineOfText {
   fn end(&self) -> usize {
      let wave = self.wave.map_or(0, |wave| wave + 1);
      self.start + wave.max(self.thickness + 4).max(self.color + COLOR)
   }
}

pub(crate) fn where_handler_goes(ix: &CodeMap<'_>, setter: usize) -> Option<(usize, usize)> {
   const REACH: usize = 12;
   kept_handler(ix, setter, |body, stored| {
      let mut near = body.after(stored).take(REACH - 1);
      near.find_map(|line| line.copies(ix)).map(|copy| copy.len)
   })
}

pub(crate) fn inline_handler_store(ix: &CodeMap<'_>, setter: usize) -> Option<(usize, usize)> {
   kept_handler(ix, setter, |body, _| {
      inline_move(ix, &body.steps, ix.isa.slot_arg(0)?)
   })
}

fn kept_handler(
   ix: &CodeMap<'_>,
   setter: usize,
   moved: impl FnOnce(&Body, usize) -> Option<usize>,
) -> Option<(usize, usize)> {
   let body = ix.func(setter).ok()?.flat_body();
   let (field, stored) = stored_handler(&body)?;
   Some((field.field()?, moved(&body, stored)?))
}

fn stored_handler(body: &Body) -> Option<(Place, usize)> {
   const REACH: usize = 6;
   body.lines().find_map(|line| {
      let mut words = line.op().stores();
      let (value, field) = words.next().filter(|(_, place)| place.size == 8)?;
      if !matches!(value, Value::Reg(_)) || !line.away_from_stack(field.base) {
         return None;
      }
      let mut near = body.lines().skip(line.at).take(REACH);
      let table = near.find(|line| {
         let mut words = line.op().stores();
         words.any(|(value, place)| {
            place == field.next() && matches!(line.value(value), Val::Addr(_))
         })
      })?;
      Some((field, table.at))
   })
}

pub(crate) fn optional_text_field(ix: &CodeMap<'_>, setter: usize) -> Option<usize> {
   let func = ix.func(setter).ok()?;
   replaced_string(&func).or_else(|| {
      let callees = func.calls().into_iter();
      let mut callees = callees.filter_map(|callee| ix.func(callee).ok());
      callees.find_map(|callee| replaced_string(&callee))
   })
}

fn replaced_string(func: &Func<'_>) -> Option<usize> {
   const REACH: usize = 5;
   const NONE_TAG: u64 = 0xFF;
   let body = func.flat_body();
   body.lines().find_map(|line| {
      let byte = line.op().load().filter(|(_, place)| place.size == 1);
      let (reg, base, disp) = match (byte, line.step.native) {
         (Some((reg, place)), _) => (reg, place.base, place.disp),
         (
            None,
            Native::Arm64(Insn::Writeback {
               rt,
               rn,
               imm,
               load: true,
            }),
         ) => (rt, rn, imm),
         _ => return None,
      };
      let unset = Op::Cmp {
         reg,
         value: NONE_TAG,
      };
      let next = body.after(line.at).take(REACH);
      let mut held = next.take_while(|line| line.op() == unset || !line.step.sets(reg));
      let replaces = disp > 0 && line.away_from_stack(base) && held.any(|line| line.op() == unset);
      replaces.then(|| usize::try_from(disp).ok())?
   })
}

fn bytes_set_after(ix: &CodeMap<'_>, ctor: usize, size: usize) -> Found<Vec<(usize, usize)>> {
   const REACH: usize = 16;
   let mut fields = Vec::new();
   for caller in ix.func(ctor)?.plain_callers().iter() {
      let body = caller.flat_body();
      for call in body.lines().filter(|line| line.op() == Op::Call(ctor)) {
         let Val::Stack(built) = call.slot() else {
            continue;
         };
         let next = body.after(call.at).take(REACH).take_while(|line| {
            !flow::calls(line.step) && !matches!(line.op(), Op::Jump(_) | Op::Fork(_) | Op::Ret)
         });
         let steps = next.clone().map(|line| *line.step).collect();
         let returned = Body::given(ix, steps, &[(ix.isa.ret(), 0)]);
         let set = next.zip(returned.lines()).filter_map(|(line, own)| {
            let (value, place) = line.op().store().filter(|(_, place)| place.size == 1)?;
            line.number(value)?;
            let by_frame = || line.on_stack(place)?.checked_sub(built);
            let field = own.in_given(place).or_else(by_frame)?;
            usize::try_from(field).ok().filter(|&field| field < size)
         });
         fields.extend(set.settled());
      }
   }
   Ok(fields.into_iter().tally())
}

fn filled(
   ix: &CodeMap<'_>,
   func: usize,
   given: &[(u8, isize)],
   depth: usize,
) -> Vec<(isize, usize)> {
   let steps = ix.func(func).map(|func| func.plain_steps());
   let body = Body::given(ix, steps.unwrap_or_default(), given);
   let mut spans = Vec::new();
   for line in body.lines() {
      if !flow::calls(line.step) {
         let cleared = ix.cleared(line.step);
         let places = line.op().stores().map(|(_, place)| place).chain(cleared);
         spans.extend(
            places.filter_map(|place| Some((line.in_given(place)?, usize::from(place.size)))),
         );
         continue;
      }
      if let (Some(to), Val::Imm(len)) = (line.arg(0).given(), line.arg(2)) {
         spans.extend(usize::try_from(len).ok().map(|len| (to, len)));
         continue;
      }
      let known = (0..32).filter(|&reg| reg != ix.isa.sp());
      let passed = known.filter_map(|reg| Some((reg, line.reg(reg).given()?)));
      let passed = passed.collect::<Vec<_>>();
      if let Some(callee) = line.op().callee()
         && depth > 0
         && !passed.is_empty()
      {
         spans.extend(filled(ix, callee, &passed, depth - 1));
      }
   }
   spans
}

fn built(ix: &CodeMap<'_>, ctor: usize, depth: usize) -> Found<Vec<(usize, usize)>> {
   let spans = filled(ix, ctor, &[(ix.isa.returns_through()?, 0)], depth);
   let inside = spans
      .into_iter()
      .filter_map(|(at, len)| Some((usize::try_from(at).ok()?, len)));
   Ok(inside.collect())
}

struct Built<'n> {
   name: &'n str,
   size: usize,
}

impl<'n> Built<'n> {
   fn within(name: &'n str, size: usize, most: usize) -> Found<Self> {
      if (1..=most).contains(&size) {
         return Ok(Self { name, size });
      }
      Err(format!(
         "{name} takes {size:#x} bytes, only {most:#x} are set aside"
      ))
   }

   fn holds(&self, end: usize) -> Found<()> {
      if end <= self.size {
         return Ok(());
      }
      Err(format!(
         "{} ends at {:#x}, a field at {end:#x}",
         self.name, self.size
      ))
   }

   fn sets(&self, ix: &CodeMap<'_>, ctor: usize, fields: &[usize]) -> Found<()> {
      const DEPTH: usize = 2;
      let spans = built(ix, ctor, DEPTH)?;
      let end = spans.iter().map(|&(at, len)| at + len).max();
      self.holds(end.ok_or_else(|| format!("{}'s constructor sets nothing", self.name))?)?;
      let skipped = fields
         .iter()
         .find(|&&field| spans.iter().all(|&(at, _)| at != field));
      skipped.map_or(Ok(()), |field| {
         Err(format!(
            "{}'s constructor leaves {field:#x} alone",
            self.name
         ))
      })
   }
}

fn debug_fields(ix: &CodeMap<'_>, func: &Func<'_>, depth: usize) -> HashMap<String, usize> {
   const NAME: usize = 64;
   const FMT: usize = 0x18;
   let Some(this) = ix.isa.arg(0) else {
      return HashMap::new();
   };
   let body = Body::given(ix, func.steps(), &[(this, 0)]);
   let described = body.lines().filter_map(|line| {
      let (Val::Addr(name), Val::Imm(len)) = (line.arg(1), line.arg(2)) else {
         return None;
      };
      let len = usize::try_from(len)
         .ok()
         .filter(|len| (1..NAME).contains(len))?;
      let field = usize::try_from(line.arg(3).given()?).ok()?;
      let fmt = match body.passed(line.at, 4) {
         Val::Addr(table) => ix.code_at(table + FMT),
         _ => None,
      };
      Some((line.op().callee()?, (name, len), field, fmt))
   });
   let described = described.collect::<Vec<_>>();
   let callees = described.iter().map(|&(callee, ..)| callee);
   let most_called = callees.tally().first().map(|&(_, callee)| callee);
   let mut fields = HashMap::new();
   for (callee, (name, len), field, fmt) in described {
      let name = ix
         .image
         .read(name, len)
         .and_then(|name| str::from_utf8(name).ok());
      let Some(name) =
         name.filter(|name| Some(callee) == most_called && !fields.contains_key(*name))
      else {
         continue;
      };
      fields.insert(name.to_owned(), field);
      let fmt = fmt.filter(|_| depth > 0).and_then(|fmt| ix.func(fmt).ok());
      let nested = fmt.map(|fmt| debug_fields(ix, &fmt, depth - 1));
      for (inner, at) in nested.into_iter().flatten() {
         fields
            .entry(format!("{name}.{inner}"))
            .or_insert(field + at);
      }
   }
   fields
}

struct FieldsOfStyle {
   fields: HashMap<String, usize>,
   bytes:  usize,
}

impl FieldsOfStyle {
   fn locate(ix: &CodeMap<'_>, bytes: usize) -> Found<Self> {
      const KNOWN: [&str; 5] = ["text", "padding", "gap", "padding.top", "gap.width"];
      let users = ix.text_users(b"StyleRefinement");
      let described = users.iter().map(|func| debug_fields(ix, func, 1));
      let fields = described
         .filter(|fields| KNOWN.iter().all(|&name| fields.contains_key(name)))
         .single("StyleRefinement Debug")?;
      Ok(Self { fields, bytes })
   }

   fn within(&self, name: &str, end: usize) -> Found<()> {
      if end <= self.bytes {
         return Ok(());
      }
      Err(format!(
         "StyleRefinement is {:#x} bytes, {name} reaches {end:#x}",
         self.bytes
      ))
   }

   fn maybe(&self, name: &str, size: usize) -> Found<Option<usize>> {
      let at = self.fields.get(name).copied();
      self.within(name, at.map_or(0, |at| at.saturating_add(size)))?;
      Ok(at)
   }

   fn at(&self, name: &str, size: usize) -> Found<usize> {
      self
         .maybe(name, size)?
         .ok_or_else(|| format!("Debug of StyleRefinement doesn't mention {name}"))
   }

   fn lengths<const N: usize>(&self, name: &str, parts: [&str; N]) -> Found<[usize; N]> {
      let mut at = [0; N];
      for (at, part) in at.iter_mut().zip(parts) {
         *at = self.at(&format!("{name}.{part}"), LENGTH)?;
      }
      Ok(at)
   }

   fn edges(&self, name: &str) -> Found<[usize; 4]> {
      self.lengths(name, ["top", "right", "bottom", "left"])
   }

   fn axes(&self, name: &str) -> Found<[usize; 2]> {
      self.lengths(name, ["width", "height"])
   }

   fn line_of_text(
      &self,
      ix: &CodeMap<'_>,
      name: &str,
      kind: &str,
      wavy: bool,
   ) -> Found<Option<LineOfText>> {
      let line = self
         .fields
         .get(name)
         .and_then(|&at| line_of_text(ix, at, kind, wavy));
      self.within(name, line.map_or(0, |line| line.end()))?;
      Ok(line)
   }

   fn text(&self, ix: &CodeMap<'_>) -> Found<TextStyle> {
      Ok(TextStyle {
         family:         self.at("text.font_family", STRING)?,
         size:           self.at("text.font_size", LENGTH)?,
         height_of_line: self.at("text.line_height", LENGTH)?,
         weight:         self.maybe("text.font_weight", LENGTH)?,
         slant:          self.maybe("text.font_style", 1)?,
         color:          self.at("text.color", COLOR)?,
         wrap:           self.at("text.white_space", 1)?,
         underline:      self.line_of_text(ix, "text.underline", "UnderlineStyle", true)?,
         strike:         self.line_of_text(
            ix,
            "text.strikethrough",
            "StrikethroughStyle",
            false,
         )?,
      })
   }

   fn flex(&self) -> Found<FlexStyle> {
      Ok(FlexStyle {
         direction: self.at("flex_direction", 1)?,
         wrap:      self.at("flex_wrap", 1)?,
         shrink:    self.at("flex_shrink", LENGTH)?,
         align:     self.at("align_items", 1)?,
         justify:   self.at("justify_content", 1)?,
         gap:       self.axes("gap")?,
      })
   }

   fn border(&self) -> Found<Border> {
      let corners = ["top_left", "top_right", "bottom_right", "bottom_left"];
      Ok(Border {
         widths:  self.edges("border_widths")?,
         corners: self.lengths("corner_radii", corners)?,
         color:   self.at("border_color", COLOR)?,
      })
   }

   fn offsets(&self, ix: &CodeMap<'_>) -> Found<StylePlaces> {
      const BACKGROUND: usize = 0x48;
      Ok(StylePlaces {
         bytes:      self.bytes,
         text:       self.text(ix)?,
         flex:       self.flex()?,
         overflow:   Overflow {
            x:        self.at("overflow.x", 1)?,
            y:        self.at("overflow.y", 1)?,
            one_axis: self.maybe("restrict_scroll_to_axis", 1)?,
         },
         border:     self.border()?,
         display:    self.at("display", 1)?,
         position:   self.at("position", 1)?,
         inset:      self.edges("inset")?,
         margin:     self.edges("margin")?,
         padding:    self.edges("padding")?,
         size:       self.axes("size")?,
         min_size:   self.axes("min_size")?,
         max_size:   self.axes("max_size")?,
         background: self.at("background", BACKGROUND)?,
         opacity:    self.at("opacity", LENGTH)?,
         cursor:     self.at("mouse_cursor", 1)?,
      })
   }
}

fn line_of_text(ix: &CodeMap<'_>, at: usize, kind: &str, wavy: bool) -> Option<LineOfText> {
   let func = ix.text_users(kind.as_bytes()).one(kind).ok()?;
   let this = ix.isa.arg(0)?;
   let body = Body::given(ix, func.steps(), &[(this, 0)]);
   let reads = body.regs.iter().flatten().filter_map(|value| {
      let (at, field) = value.read_from_given()?;
      usize::try_from(field).ok().filter(|_| at == 0)
   });
   let (first, second, last) = match (wavy, &reads.settled()[..]) {
      (true, &[first, second, last]) => (first, second, Some(last)),
      (false, &[first, second]) => (first, second, None),
      _ => return None,
   };
   let (color, thickness) = if second - first >= COLOR {
      (first, second)
   } else {
      (second, first)
   };
   let aligned = (color | thickness).is_multiple_of(4);
   let apart = thickness > color || thickness + 4 <= color;
   let ends = thickness > color || last.is_none_or(|last| last - color >= COLOR);
   (aligned && apart && ends).then_some(LineOfText {
      start: at,
      color,
      thickness,
      wave: last,
   })
}

fn sized(line: &Line<'_>) -> Option<(u64, u64)> {
   match (line.arg(0), line.arg(1)) {
      (Val::Imm(size), Val::Imm(align)) if flow::calls(line.step) => Some((size, align)),
      _ => None,
   }
}

fn result_it_keeps(ix: &CodeMap<'_>, body: &Body, call: usize) -> Option<Place> {
   let mut lines = body.after(call);
   let mut stored = None;
   flow::follow(
      ix.isa,
      &body.steps[call + 1..],
      ix.isa.ret(),
      |step, holds| {
         let Some(line) = lines.next() else {
            return;
         };
         let mut words = step.op.stores().filter(|&(value, place)| {
            place.size == 8
               && matches!(value, Value::Reg(reg) if holds(reg))
               && line.away_from_stack(place.base)
         });
         stored = stored.or_else(|| words.next().map(|(_, place)| place));
      },
   );
   stored
}

fn shape_of_div(ix: &CodeMap<'_>, gpui: &Gpui) -> Found<ShapeOfDiv> {
   const CHILDREN: usize = 0x48;
   let first = ix.isa.takes(0)?;
   let child = ix.func(gpui.div.on_box)?.flat_body();
   let pushed = child.lines().find_map(|line| {
      let Op::Offset { reg, base, disp } = line.op() else {
         return None;
      };
      let mut next = child.after(line.at).take(3);
      let pushes = reg == first
         && disp > 0
         && line.away_from_stack(base)
         && next.any(|line| flow::calls(line.step));
      pushes.then(|| usize::try_from(disp).ok())?
   });
   let children = pushed.ok_or("Div keeps its children nowhere")?;
   let moved = built(ix, gpui.div.on_box, 0)?;
   let size = moved.iter().map(|&(at, len)| at + len).max();
   let div = Built::within("Div", size.ok_or("Div is never moved")?, BOX_SPACE)?;

   let new = ix.func(gpui.div.make)?.flat_body();
   let allocates = new.lines().find_map(|line| {
      let (size, _) =
         sized(&line).filter(|(size, align)| *align == 8 && (0x100..0x2000).contains(size))?;
      Some((line.at, usize::try_from(size).ok()?))
   });
   let (call, bytes) = allocates.ok_or("Div::new boxes no Interactivity")?;
   let boxed = result_it_keeps(ix, &new, call).and_then(Place::field);
   let at = boxed.ok_or("Div::new drops its Interactivity")?;
   div.holds(children + CHILDREN)?;
   div.holds(at + 8)?;
   div.sets(ix, gpui.div.make, &[at])?;
   Ok(ShapeOfDiv {
      bytes: div.size,
      children,
      interactivity: Boxed { at, bytes },
   })
}

fn shape_of_switch(ix: &CodeMap<'_>, gpui: &Gpui) -> Found<ShapeOfSwitch> {
   let (changed, size) =
      where_handler_goes(ix, gpui.switch.changed).ok_or("Switch::on_change stores no handler")?;
   let switch = Built::within("Switch", size, SCRATCH_BYTES)?;
   let string = |setter: usize| {
      let field = optional_text_field(ix, setter);
      field.ok_or_else(|| format!("the Switch setter at {setter:#x} replaces no string"))
   };
   let (label, about) = (string(gpui.switch.label)?, string(gpui.switch.about)?);
   switch.holds(label.max(about) + STRING)?;
   switch.holds(changed + RC_DYN)?;
   switch.sets(ix, gpui.switch.make, &[changed])?;
   Ok(ShapeOfSwitch {
      label,
      about,
      changed,
   })
}

fn shape_of_button(ix: &CodeMap<'_>, gpui: &Gpui) -> Found<ShapeOfButton> {
   const AHEAD: usize = 3;
   let (clicked, size) =
      where_handler_goes(ix, gpui.button.clicked).ok_or("Button::on_click stores no handler")?;
   let button = Built::within("Button", size, SCRATCH_BYTES)?;
   button.holds(clicked + RC_DYN)?;
   let set = bytes_set_after(ix, gpui.button.make, size)?;
   let (look, scale) = match set[..] {
      [(top, look), (second, scale), ref rest @ ..]
         if top >= AHEAD * second
            && rest
               .first()
               .is_none_or(|&(third, _)| second >= AHEAD * third) =>
      {
         (look, scale)
      },
      _ => (SCRATCH_BYTES, SCRATCH_BYTES),
   };
   let mut fields = vec![clicked, look, scale];
   fields.retain(|&field| field < size);
   button.sets(ix, gpui.button.make, &fields)?;
   Ok(ShapeOfButton {
      clicked,
      look,
      scale,
   })
}

fn bytes_of_style(ix: &CodeMap<'_>, div_new: usize) -> Found<usize> {
   const HEAD: usize = 40;
   let callees = ix.func(div_new)?.calls().into_iter();
   let mut callees = callees.filter_map(|callee| ix.func(callee).ok());
   let boxed = callees.find_map(|callee| {
      let mut head = callee.plain_steps();
      head.truncate(HEAD);
      let body = Body::new(ix, head);
      let mut sizes = body.lines().filter_map(|line| sized(&line));
      sizes.find(|(size, align)| *align == 8 && (0x200..=0x400).contains(size))
   });
   let size = boxed.and_then(|(size, _)| usize::try_from(size).ok());
   size.ok_or_else(|| "Interactivity::default boxes no StyleRefinement".to_owned())
}

pub fn all_shapes(ix: &CodeMap<'_>, gpui: &Gpui) -> Found<GpuiLayout> {
   let style = FieldsOfStyle::locate(ix, bytes_of_style(ix, gpui.div.make)?)?;
   Ok(GpuiLayout {
      div:    shape_of_div(ix, gpui)?,
      switch: shape_of_switch(ix, gpui)?,
      button: shape_of_button(ix, gpui)?,
      style:  style.offsets(ix)?,
   })
}
