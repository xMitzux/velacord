use std::f32::consts::TAU;

use super::{
   paint::{
      Area,
      Brush,
      Canvas,
      Picture,
      Shape,
      see_through,
   },
   surface::{
      Letters,
      Surface,
      Weight,
   },
};

pub const WIDE: f32 = 840.0;
pub const HIGH: f32 = 500.0;
pub const BAR: f32 = 44.0;

const LEFT: f32 = 48.0;
const ROOM: f32 = 424.0;
const TEXT_ROOM: f32 = 390.0;
const TOP: f32 = 44.0;
const FREE: f32 = 318.0;
const SEA: f32 = 398.0;
const START: f32 = 76.0;
const GOAL: f32 = 764.0;
const MOST_CHOICES: usize = 4;

const WHITE: u32 = 0x00FF_FFFF;
const STARLIGHT: u32 = 0x00F3_F1FB;
const MIST: u32 = 0x00C3_C4DE;
const EMBER: u32 = 0x00F4_D58D;
const LILAC: u32 = 0x00B9_A4FF;
const NIGHT: u32 = 0x0008_091C;

const STARS: [(f32, f32, f32); 8] = [
   (764.4, 171.3, 2.4),
   (703.5, 257.5, 2.4),
   (638.7, 261.1, 2.0),
   (578.4, 255.9, 1.7),
   (492.0, 195.7, 2.0),
   (547.5, 110.2, 1.6),
   (623.8, 91.0, 1.7),
   (663.2, 125.6, 2.2),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
   Pick(usize),
   Install,
   Restart,
   Again,
   Open,
   Leave,
   Shrink,
   Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
   Ready,
   Loading,
   Running,
   Done,
   Stopped {
      title: &'static str,
      text:  String,
      again: bool,
   },
}

pub struct Choice {
   pub name:   String,
   pub folder: String,
}

pub struct View {
   pub page:    Page,
   pub choices: Vec<Choice>,
   pub picked:  usize,
   pub step:    &'static str,
   pub part:    f32,
   pub got:     u64,
   pub whole:   Option<u64>,
   pub time:    f32,
   pub over:    Option<Press>,
   pub down:    bool,
   pub focus:   Option<Press>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Control {
   pub press: Press,
   pub area:  Area,
}

struct Words {
   text:   String,
   weight: Weight,
   size:   f32,
   at:     (f32, f32),
   color:  u32,
}

struct Title {
   text: String,
   unit: &'static str,
   face: &'static str,
   size: f32,
   at:   (f32, f32),
}

#[derive(Default)]
struct Layout {
   controls: Vec<Control>,
   words:    Vec<Words>,
   titles:   Vec<Title>,
}

pub struct Scene {
   sky:   Surface,
   scale: f32,
}

impl Scene {
   pub fn new(sky: &Picture, scale: f32) -> Option<Self> {
      let surface = blank(scale)?;
      Canvas::on(surface.hdc)?.picture(sky, surface.wide, surface.high);
      Some(Self {
         sky: surface,
         scale,
      })
   }

   pub fn draw(&self, target: &Surface, view: &View) -> Vec<Control> {
      let layout = view.layout(target, self.scale);
      self.sky.copy_to(target.hdc);
      if let Some(canvas) = Canvas::on(target.hdc) {
         canvas.scaled(self.scale, self.scale);
         sail(&canvas, view);
         sea(&canvas, view);
         bar(&canvas, view);
         for control in &layout.controls {
            view.control(&canvas, control);
         }
         for title in &layout.titles {
            let color = see_through(STARLIGHT, 1.0);
            let wide = canvas.words(&title.text, title.face, title.size, title.at, color);
            if !title.unit.is_empty() {
               let half = title.size / 2.0;
               let at = (title.at.0 + wide + 10.0, half.mul_add(1.079, title.at.1));
               let color = see_through(0x00CF_C6F5, 1.0);
               canvas.words(title.unit, title.face, half, at, color);
            }
         }
      }
      for words in &layout.words {
         Letters::on(target.hdc, words.weight, words.size, self.scale).draw(
            &words.text,
            words.at.0,
            words.at.1,
            words.color,
         );
      }
      layout.controls
   }
}

pub fn blank(scale: f32) -> Option<Surface> {
   let [wide, high] = [WIDE, HIGH].map(|side| (side * scale).round() as i32);
   Surface::new(wide, high)
}

impl View {
   pub const fn main(&self) -> Option<Press> {
      match self.page {
         Page::Ready => Some(Press::Install),
         Page::Loading => None,
         Page::Running => Some(Press::Restart),
         Page::Done => Some(Press::Open),
         Page::Stopped { again, .. } => Some(if again { Press::Again } else { Press::Leave }),
      }
   }

   pub fn headline(&self) -> String {
      match &self.page {
         Page::Ready => "Install Velacord".to_owned(),
         Page::Loading => {
            format!("{} {}%", self.step, self.percent())
         },
         Page::Running => "Discord is open".to_owned(),
         Page::Done => "Velacord is ready".to_owned(),
         Page::Stopped { title, .. } => (*title).to_owned(),
      }
   }

   const fn percent(&self) -> u32 {
      (self.part * 100.0) as u32
   }

   fn layout(&self, target: &Surface, scale: f32) -> Layout {
      let measure = Measure { target, scale };
      let mut layout = Layout::default();
      layout.words.push(Words {
         text:   "Velacord".to_owned(),
         weight: Weight::Strong,
         size:   13.0,
         at:     (49.0, 13.0),
         color:  STARLIGHT,
      });
      match &self.page {
         Page::Ready => self.choices(&mut layout, &measure),
         Page::Loading => self.progress(&mut layout),
         Page::Running => {
            layout.message(
               &measure,
               "Discord is open",
               "Velacord has to restart Discord to load. If you are in a call, it will end.",
               &[
                  (Press::Restart, "Restart Discord"),
                  (Press::Leave, "Not now"),
               ],
            );
         },
         Page::Done => {
            layout.message(
               &measure,
               "Velacord is ready",
               "Next time, use the Velacord shortcut. You'll find plugins and themes in Discord's \
                settings.",
               &[(Press::Open, "Open Discord")],
            );
         },
         Page::Stopped { title, text, again } => {
            let buttons = [(Press::Again, "Try again"), (Press::Leave, "Close")];
            layout.message(&measure, title, text, &buttons[usize::from(!again)..]);
         },
      }
      for (press, x) in [(Press::Shrink, WIDE - 92.0), (Press::Close, WIDE - 46.0)] {
         layout.controls.push(Control {
            press,
            area: Area::new(x, 0.0, 46.0, BAR),
         });
      }
      layout
   }

   fn choices(&self, layout: &mut Layout, measure: &Measure<'_>) {
      const NOTE: &str = "Adds a Velacord shortcut. Invite links and Windows startup will open \
                          Discord with Velacord. Undo it any time in Discord's settings.";
      let note = measure.lines(Weight::Plain, 13.0, NOTE, ROOM);
      let shown = self.choices.len().min(MOST_CHOICES);
      let rows = shown.div_ceil(2) as f32;
      let cards = rows.mul_add(72.0, -10.0);
      let text = note.len() as f32 * 19.5;
      let gaps = if rows > 1.0 {
         [14.0, 12.0, 14.0]
      } else {
         [22.0, 16.0, 20.0]
      };
      let high = gaps.iter().sum::<f32>() + 40.0 + cards + text + 42.0;
      let mut y = layout.title("Install Velacord", (FREE - high).mul_add(0.5, TOP)) + gaps[0];
      for (at, choice) in self.choices.iter().take(shown).enumerate() {
         let x = LEFT + if at % 2 == 0 { 0.0 } else { 217.0 };
         let area = Area::new(x, y + (at / 2) as f32 * 72.0, 207.0, 62.0);
         layout.controls.push(Control {
            press: Press::Pick(at),
            area,
         });
         for (words, weight, size, down, color) in [
            (&choice.name, Weight::Strong, 15.0, 11.0, STARLIGHT),
            (&choice.folder, Weight::Plain, 12.5, 32.0, MIST),
         ] {
            layout.words.push(Words {
               text: measure.short(weight, size, words, 151.0),
               weight,
               size,
               at: (x + 42.0, y + (at / 2) as f32 * 72.0 + down),
               color,
            });
         }
      }
      y += cards + gaps[1];
      layout.lines(note, 13.0, 19.5, y);
      layout.buttons(measure, &[(Press::Install, "Install")], y + text + gaps[2]);
   }

   fn progress(&self, layout: &mut Layout) {
      layout.titles.push(Title {
         text: self.step.to_owned(),
         unit: "",
         face: "Segoe UI Semibold",
         size: 18.0,
         at:   (LEFT, 119.0),
      });
      let megabytes = |bytes: u64| bytes as f64 / f64::from(1 << 20);
      let (count, unit, size) = self.whole.map_or_else(
         || (format!("{:.1}", megabytes(self.got)), "MB", String::new()),
         |whole| {
            let whole = megabytes(whole);
            let text = format!("{:.1} of {whole:.1} MB", whole * f64::from(self.part));
            (self.percent().to_string(), "%", text)
         },
      );
      layout.titles.push(Title {
         text: count,
         unit,
         face: "Segoe UI Light",
         size: 112.0,
         at: (LEFT - 5.0, 125.0),
      });
      layout.lines(vec![size], 15.0, 22.5, 265.0);
   }

   fn control(&self, canvas: &Canvas, control: &Control) {
      let area = control.area;
      let over = self.over == Some(control.press);
      let pressed = over && self.down;
      match control.press {
         Press::Shrink | Press::Close => return,
         Press::Pick(at) => {
            let shape = Shape::card(area.inside(0.75), 10.0);
            let dot = (area.x + 22.0, area.y + 23.0);
            if at == self.picked {
               canvas.fill(&shape, see_through(NIGHT, 0.4));
               canvas.fill(&shape, see_through(0x005C_48BE, 0.4));
               canvas.outline(&shape, see_through(0x00B3_A0FF, 1.0), 1.5);
               canvas.outline(
                  &Shape::disc(dot.0, dot.1, 5.5, 5.5),
                  see_through(0x00CF_C2FF, 1.0),
                  5.0,
               );
            } else {
               canvas.fill(&shape, see_through(NIGHT, 0.6));
               if over {
                  canvas.fill(&shape, see_through(WHITE, 0.05));
               }
               canvas.outline(
                  &shape,
                  see_through(WHITE, if over { 0.26 } else { 0.14 }),
                  1.0,
               );
               canvas.outline(
                  &Shape::disc(dot.0, dot.1, 7.25, 7.25),
                  see_through(WHITE, 0.45),
                  1.5,
               );
            }
         },
         press if Some(press) == self.main() => {
            for (reach, light) in [(9.0, 0.05), (6.0, 0.07), (3.0, 0.1)] {
               let mut halo = area.inside(-reach);
               halo.y += 5.0;
               canvas.fill(
                  &Shape::card(halo, 10.0 + reach),
                  see_through(0x004A_3CBE, light),
               );
            }
            let shape = Shape::card(area, 10.0);
            let brush = Brush::between(
               (area.x, area.y),
               (area.x + area.wide, area.y + area.high),
               &[
                  (0.0, see_through(0x007D_52E6, 1.0)),
                  (1.0, see_through(0x003A_72DC, 1.0)),
               ],
            );
            canvas.fill_with(&shape, &brush);
            let edge = Brush::between((0.0, area.y), (0.0, area.y + 14.0), &[
               (0.0, see_through(WHITE, 0.34)),
               (1.0, see_through(WHITE, 0.0)),
            ]);
            let top = Shape::lines(&[
               (area.x + 9.0, area.y + 0.6),
               (area.x + area.wide - 9.0, area.y + 0.6),
            ]);
            canvas.outline_with(&top, &edge, 1.0, &[]);
            if over {
               canvas.fill(&shape, see_through(WHITE, if pressed { 0.0 } else { 0.1 }));
            }
            if pressed {
               canvas.fill(&shape, see_through(NIGHT, 0.16));
            }
         },
         _ => {
            let shape = Shape::card(area.inside(0.5), 10.0);
            canvas.fill(&shape, see_through(NIGHT, 0.6));
            if over {
               canvas.fill(
                  &shape,
                  see_through(WHITE, if pressed { 0.03 } else { 0.08 }),
               );
            }
            canvas.outline(&shape, see_through(WHITE, 0.2), 1.0);
         },
      }
      if self.focus == Some(control.press) {
         canvas.outline(
            &Shape::card(area.inside(-3.5), 13.0),
            see_through(WHITE, 0.9),
            1.5,
         );
      }
   }
}

struct Measure<'a> {
   target: &'a Surface,
   scale:  f32,
}

impl Measure<'_> {
   fn letters(&self, weight: Weight, size: f32) -> Letters {
      Letters::on(self.target.hdc, weight, size, self.scale)
   }

   fn lines(&self, weight: Weight, size: f32, words: &str, room: f32) -> Vec<String> {
      self.letters(weight, size).lines(words, room)
   }

   fn short(&self, weight: Weight, size: f32, words: &str, room: f32) -> String {
      let mut words = words.to_owned();
      self.letters(weight, size).shorten(&mut words, room);
      words
   }
}

impl Layout {
   fn title(&mut self, text: &str, y: f32) -> f32 {
      self.titles.push(Title {
         text: text.to_owned(),
         unit: "",
         face: "Segoe UI Semibold",
         size: 36.0,
         at:   (LEFT - 2.0, y - 5.0),
      });
      y + 40.0
   }

   fn lines(&mut self, lines: Vec<String>, size: f32, step: f32, top: f32) {
      let lead = size.mul_add(-1.33, step) / 2.0;
      for (at, text) in lines.into_iter().enumerate() {
         self.words.push(Words {
            text,
            weight: Weight::Plain,
            size,
            at: (LEFT, (at as f32).mul_add(step, top + lead)),
            color: MIST,
         });
      }
   }

   fn buttons(&mut self, measure: &Measure<'_>, buttons: &[(Press, &str)], y: f32) {
      let letters = measure.letters(Weight::Strong, 15.0);
      let mut x = LEFT;
      for &(press, label) in buttons {
         let wide = letters.wide(label) + 52.0;
         self.controls.push(Control {
            press,
            area: Area::new(x, y, wide, 42.0),
         });
         self.words.push(Words {
            text:   label.to_owned(),
            weight: Weight::Strong,
            size:   15.0,
            at:     (x + 26.0, y + 10.5),
            color:  WHITE,
         });
         x += wide + 10.0;
      }
   }

   fn message(
      &mut self,
      measure: &Measure<'_>,
      title: &str,
      text: &str,
      buttons: &[(Press, &str)],
   ) {
      let mut lines = Vec::new();
      for part in text.split('\n') {
         lines.extend(measure.lines(Weight::Plain, 15.0, part, TEXT_ROOM));
      }
      lines.truncate(6);
      let tall = lines.len() as f32 * 22.5;
      let high = 40.0 + 12.0 + tall + 24.0 + 42.0;
      let y = self.title(title, (FREE - high).mul_add(0.5, TOP)) + 12.0;
      self.lines(lines, 15.0, 22.5, y);
      self.buttons(measure, buttons, y + tall + 24.0);
   }
}

fn bar(canvas: &Canvas, view: &View) {
   canvas.at((20.0, 12.0), |canvas| {
      canvas.scaled(0.2, 0.2);
      canvas.outline(
         &Shape::lines(&[(26.0, 36.0), (50.0, 82.0), (74.0, 36.0)]),
         see_through(0x00B7_9CFF, 1.0),
         15.0,
      );
      canvas.at((50.0, 20.0), |canvas| {
         canvas.fill(&Shape::spark(17.0), see_through(EMBER, 1.0));
      });
   });
   for (press, x) in [(Press::Shrink, WIDE - 92.0), (Press::Close, WIDE - 46.0)] {
      if view.over == Some(press) {
         let color = if press == Press::Close {
            see_through(0x00C4_2B1C, if view.down { 0.8 } else { 1.0 })
         } else {
            see_through(WHITE, if view.down { 0.07 } else { 0.12 })
         };
         let corners = [
            (x, 0.0),
            (x + 46.0, 0.0),
            (x + 46.0, BAR),
            (x, BAR),
            (x, 0.0),
         ];
         canvas.fill(&Shape::lines(&corners), color);
      }
   }
   let sign = see_through(0x00DC_DCEF, 1.0);
   let (middle, y) = (WIDE - 69.0, BAR / 2.0);
   canvas.outline(
      &Shape::lines(&[(middle - 5.0, y), (middle + 5.0, y)]),
      sign,
      1.0,
   );
   let middle = WIDE - 23.0;
   for tilt in [-5.0, 5.0] {
      let ends = [(middle - 5.0, y - tilt), (middle + 5.0, y + tilt)];
      canvas.outline(&Shape::lines(&ends), sign, 1.0);
   }
}

fn sail(canvas: &Canvas, view: &View) {
   let points = STARS.map(|(x, y, _)| (x, y));
   let next = |at: usize| points[(at + 1) % points.len()];
   let lengths = std::array::from_fn::<_, 8, _>(|at| {
      let (from, to) = (points[at], next(at));
      (to.0 - from.0).hypot(to.1 - from.1)
   });
   let whole = lengths.iter().sum::<f32>();
   let mut course = points.to_vec();
   course.push(points[0]);
   canvas.outline_with(
      &Shape::lines(&course),
      &Brush::plain(see_through(WHITE, 0.42)),
      1.1,
      &[0.1, 5.0],
   );

   let mut left = view.part.clamp(0.0, 1.0) * whole;
   let mut reached = vec![points[0]];
   let mut lights = [0.0_f32; 8];
   for (at, length) in lengths.into_iter().enumerate() {
      if left <= 0.0 {
         break;
      }
      let share = (left / length).min(1.0);
      let (from, to) = (points[at], next(at));
      reached.push((
         (to.0 - from.0).mul_add(share, from.0),
         (to.1 - from.1).mul_add(share, from.1),
      ));
      left -= length;
      if at < 7 {
         lights[at + 1] = (left / 26.0).clamp(0.0, 1.0);
      }
   }
   if view.part >= 1.0 {
      lights = [1.0; 8];
   }
   let faint = if matches!(view.page, Page::Stopped { .. }) {
      0.35
   } else {
      1.0
   };
   if reached.len() > 1 {
      let rope = Shape::lines(&reached);
      for (width, light) in [(9.0, 0.07), (6.0, 0.1), (3.4, 0.16)] {
         canvas.outline(&rope, see_through(LILAC, light * faint), width);
      }
      canvas.outline(&rope, see_through(0x00EF_EAFF, faint), 1.3);
   }
   for (&(x, y, size), light) in STARS.iter().zip(lights).skip(1) {
      if light > 0.0 {
         canvas.glow((x, y), size * 7.0, &[
            (0.0, see_through(WHITE, 0.85 * light)),
            (0.25, see_through(0x00C9_B8FF, 0.4 * light)),
            (1.0, see_through(0x008B_5CF6, 0.0)),
         ]);
      }
      canvas.fill(
         &Shape::disc(x, y, size, size),
         see_through(WHITE, light.mul_add(0.2, 0.8)),
      );
   }
   let (x, y, _) = STARS[0];
   let breath = (view.time / 3.4 * TAU).sin().mul_add(0.06, 0.94);
   let light = breath * if view.page == Page::Done { 1.0 } else { 0.5 };
   gold(canvas, (x, y), 52.0, light);
   canvas.at((x, y), |canvas| {
      canvas.fill(&Shape::spark(13.0), see_through(EMBER, 1.0));
   });
}

fn gold(canvas: &Canvas, at: (f32, f32), reach: f32, light: f32) {
   canvas.glow(at, reach, &[
      (0.0, see_through(0x00FF_E9B8, 0.85 * light)),
      (0.3, see_through(EMBER, 0.3 * light)),
      (1.0, see_through(0x00F4_B35D, 0.0)),
   ]);
}

fn sea(canvas: &Canvas, view: &View) {
   let part = view.part.clamp(0.0, 1.0);
   let x = (GOAL - START).mul_add(part, START);
   let faint = if matches!(view.page, Page::Stopped { .. }) {
      0.35
   } else {
      1.0
   };
   if view.page == Page::Done {
      for at in 0..22 {
         let step = at as f32;
         let sway = (step.mul_add(2.4, view.time * 0.9)).sin() * step.mul_add(0.5, 3.0);
         let wide = step.mul_add(-0.35, 15.0) * (step * 1.7).sin().abs().mul_add(0.45, 0.55);
         let light = 0.55 * (1.0 - step / 23.0);
         let (x, y) = (STARS[0].0 + sway, step.mul_add(3.7, SEA + 6.0));
         for (more, share) in [(1.6, 0.35), (0.0, 0.65)] {
            canvas.fill(
               &Shape::disc(x, y, more * 2.0 + wide, more * 0.5 + 1.0),
               see_through(0x00FF_DF9E, light * share),
            );
         }
      }
   }
   if x - 16.0 > START + 4.0 {
      let line = Shape::lines(&[(START, SEA), (x - 16.0, SEA)]);
      for (width, light) in [(11.0, 0.08), (7.0, 0.11), (4.0, 0.17), (2.0, 1.0)] {
         let light = light * faint;
         let brush = Brush::between((START - 1.0, 0.0), (GOAL, 0.0), &[
            (0.0, see_through(0x00A4_8CFF, 0.0)),
            (0.35, see_through(LILAC, light)),
            (1.0, see_through(0x00FF_E3A3, light)),
         ]);
         canvas.outline_with(&line, &brush, width, &[]);
      }
   }
   let lift = (view.time * 1.9).sin() * 1.1;
   let lean = (view.time * 1.3).sin() * 1.5;
   canvas.at((x, SEA + 7.0 - lift), |canvas| {
      canvas.scaled(1.0, -0.62);
      canvas.turned(lean);
      boat(canvas, 0.28);
   });
   canvas.at((x, SEA + 1.0 + lift), |canvas| {
      canvas.turned(lean);
      gold(canvas, (0.5, -47.0), 13.0, 1.0);
      boat(canvas, 1.0);
      canvas.at((0.5, -47.0), |canvas| {
         canvas.fill(&Shape::spark(4.5), see_through(0x00FF_E9B8, 1.0));
      });
   });
}

fn bend(from: (f32, f32), over: (f32, f32), to: (f32, f32)) -> [(f32, f32); 3] {
   let toward = |at: (f32, f32)| {
      (
         (over.0 - at.0).mul_add(2.0 / 3.0, at.0),
         (over.1 - at.1).mul_add(2.0 / 3.0, at.1),
      )
   };
   [toward(from), toward(to), to]
}

fn boat(canvas: &Canvas, light: f32) {
   let cloth = |from: (f32, f32), to: (f32, f32), light: f32| {
      Brush::between(from, to, &[
         (0.0, see_through(WHITE, light)),
         (1.0, see_through(0x00B9_A6FF, light)),
      ])
   };
   let main = Shape::curves((-1.0, -45.0), &[
      [(-13.0, -31.0), (-20.0, -17.0), (-21.0, -7.0)],
      bend((-21.0, -7.0), (-11.0, -9.0), (-1.0, -7.0)),
   ]);
   canvas.fill_with(&main, &cloth((-22.0, -46.0), (4.0, -4.0), light));
   let front = Shape::curves((2.5, -40.0), &[
      [(11.0, -28.0), (18.0, -17.0), (23.0, -8.0)],
      bend((23.0, -8.0), (12.0, -10.0), (2.5, -7.5)),
   ]);
   canvas.fill_with(&front, &cloth((0.0, -41.0), (24.0, -4.0), light * 0.86));
   let mast = [
      (-0.2, -47.0),
      (1.3, -47.0),
      (1.3, -3.0),
      (-0.2, -3.0),
      (-0.2, -47.0),
   ];
   canvas.fill(&Shape::lines(&mast), see_through(0x00D9_CEFF, light));
   let hull = Shape::curves((-22.0, -4.5), &[
      bend((-22.0, -4.5), (0.0, -1.5), (26.0, -5.5)),
      bend((26.0, -5.5), (21.0, 3.5), (12.0, 4.0)),
      [(4.0, 4.0), (-4.0, 4.0), (-12.0, 4.0)],
      bend((-12.0, 4.0), (-19.0, 3.5), (-22.0, -4.5)),
   ]);
   let wood = Brush::between((0.0, -6.0), (0.0, 5.0), &[
      (0.0, see_through(0x00CD_BFFF, light)),
      (1.0, see_through(0x005A_46B4, light)),
   ]);
   canvas.fill_with(&hull, &wood);
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::setup::paint::Engine;

   const SKY: &[u8] = include_bytes!("../../sky.jpg");

   fn view(page: Page, choices: usize, part: f32, whole: Option<u64>) -> View {
      let folders = [
         "DiscordPhoenix",
         "DiscordCanary",
         r"Programs\Discord PTB",
         r"D:\Some very long folder\with another one inside\DiscordDevelopment",
      ];
      let names = [
         "Discord",
         "Discord Canary",
         "Discord PTB",
         "Discord Development",
      ];
      View {
         page,
         choices: names
            .into_iter()
            .zip(folders)
            .take(choices)
            .map(|(name, folder)| {
               Choice {
                  name:   name.to_owned(),
                  folder: folder.to_owned(),
               }
            })
            .collect(),
         picked: 0,
         step: "Downloading Velacord",
         part,
         got: 21_000_000,
         whole,
         time: 0.0,
         over: None,
         down: false,
         focus: None,
      }
   }

   fn stopped(title: &'static str, text: &str, again: bool) -> Page {
      Page::Stopped {
         title,
         text: text.to_owned(),
         again,
      }
   }

   fn save(surface: &Surface, name: &str) {
      let Some(folder) = std::env::var_os("VELACORD_PICTURES") else {
         return;
      };
      let pixels = surface.pixels();
      let mut file = b"BM".to_vec();
      let size = 54 + pixels.len() as u32;
      for number in [size, 0, 54, 40] {
         file.extend(number.to_le_bytes());
      }
      file.extend(surface.wide.to_le_bytes());
      file.extend((-surface.high).to_le_bytes());
      file.extend([1, 0, 32, 0]);
      file.extend([0; 24]);
      file.extend(pixels);
      std::fs::write(
         std::path::Path::new(&folder).join(format!("{name}.bmp")),
         file,
      )
      .unwrap();
   }

   #[test]
   #[ignore = "prints how long a picture takes"]
   fn time_to_draw() {
      let _engine = Engine::start().unwrap();
      let sky = Picture::read(SKY).unwrap();
      for scale in [1.0, 1.5, 2.0] {
         let scene = Scene::new(&sky, scale).unwrap();
         let surface = blank(scale).unwrap();
         for (name, page) in [
            ("ready", Page::Ready),
            ("loading", Page::Loading),
            ("done", Page::Done),
         ] {
            let view = view(page, 2, 0.8, Some(32_894_976));
            let started = std::time::Instant::now();
            for _ in 0..60 {
               scene.draw(&surface, &view);
            }
            println!("{name} {scale}: {:?}", started.elapsed() / 60);
         }
      }
   }

   #[test]
   fn every_page_fits_the_window() {
      let _engine = Engine::start().unwrap();
      let sky = Picture::read(SKY).unwrap();
      let whole = Some(32_894_976);
      let long = "Velacord couldn't install itself into \
                  C:\\Users\\someone\\AppData\\Local\\Velacord: the file is open in another \
                  program and can't be replaced right now (os error 32)";
      let mut over = view(Page::Ready, 4, 0.0, None);
      over.over = Some(Press::Pick(1));
      over.focus = Some(Press::Install);
      let pages = [
         ("ready", view(Page::Ready, 2, 0.0, None)),
         ("ready-one", view(Page::Ready, 1, 0.0, None)),
         ("ready-four", over),
         ("loading", view(Page::Loading, 2, 0.64, whole)),
         ("loading-start", view(Page::Loading, 2, 0.0, whole)),
         ("loading-full", view(Page::Loading, 2, 1.0, whole)),
         ("loading-unknown", view(Page::Loading, 2, 0.3, None)),
         ("running", view(Page::Running, 2, 1.0, whole)),
         ("done", view(Page::Done, 2, 1.0, whole)),
         (
            "stopped",
            view(
               stopped(
                  "The download stopped",
                  "Check your internet connection, then try again.\nHTTP 404",
                  true,
               ),
               2,
               0.42,
               whole,
            ),
         ),
         (
            "stopped-long",
            view(stopped("That didn't work", long, true), 2, 1.0, whole),
         ),
         (
            "missing",
            view(
               stopped(
                  "Discord Phoenix is missing",
                  "Install Discord Phoenix first, then open this window again.",
                  false,
               ),
               0,
               0.0,
               None,
            ),
         ),
      ];
      for scale in [1.0, 1.5, 2.0] {
         let scene = Scene::new(&sky, scale).unwrap();
         let surface = blank(scale).unwrap();
         for (name, view) in &pages {
            let controls = scene.draw(&surface, view);
            save(&surface, &format!("{name}-{scale}"));
            let layout = view.layout(&surface, scale);
            for words in &layout.words {
               let letters = Letters::on(surface.hdc, words.weight, words.size, scale);
               let right = words.at.0 + letters.wide(&words.text);
               assert!(right <= LEFT + ROOM + 1.0, "{name}: {}", words.text);
               let bottom = words.size.mul_add(1.4, words.at.1);
               assert!(bottom < SEA - 20.0, "{name}: {}", words.text);
            }
            let main = view.main();
            assert_eq!(
               controls
                  .iter()
                  .filter(|one| Some(one.press) == main)
                  .count(),
               usize::from(main.is_some()),
               "{name}"
            );
            for (at, one) in controls.iter().enumerate() {
               let area = one.area;
               assert!(
                  area.x >= 0.0 && area.x + area.wide <= WIDE,
                  "{name} {one:?}"
               );
               assert!(
                  area.y >= 0.0 && area.y + area.high < SEA - 46.0,
                  "{name} {one:?}"
               );
               for other in &controls[at + 1..] {
                  let apart = area.x + area.wide <= other.area.x
                     || other.area.x + other.area.wide <= area.x
                     || area.y + area.high <= other.area.y
                     || other.area.y + other.area.high <= area.y;
                  assert!(apart, "{name}: {one:?} {other:?}");
               }
            }
         }
      }
   }
}
