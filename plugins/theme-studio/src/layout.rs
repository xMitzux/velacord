use crate::design::{
   Background,
   Place as Edge,
};

pub const SIZE_MOST: f32 = 2000.0;
pub const SHARE_LEAST: f32 = 2.0;
pub const SHARE_MOST: f32 = 100.0;
pub const CORNERS_MOST: f32 = 200.0;
const PARTS: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
   Servers,
   Channels,
   Chat,
   Members,
   Panel,
   TitleBar,
   MessageBox,
}

impl Part {
   pub const ALL: [Self; PARTS] = [
      Self::Servers,
      Self::Channels,
      Self::Chat,
      Self::Members,
      Self::Panel,
      Self::TitleBar,
      Self::MessageBox,
   ];

   pub const fn key(self) -> &'static str {
      match self {
         Self::Servers => "s",
         Self::Channels => "c",
         Self::Chat => "h",
         Self::Members => "m",
         Self::Panel => "p",
         Self::TitleBar => "t",
         Self::MessageBox => "b",
      }
   }

   pub const fn label(self) -> &'static str {
      match self {
         Self::Servers => "Server bar",
         Self::Channels => "Channel list",
         Self::Chat => "Chat",
         Self::Members => "Member list",
         Self::Panel => "Your panel",
         Self::TitleBar => "Title bar",
         Self::MessageBox => "Message box",
      }
   }

   pub fn from_key(key: &str) -> Option<Self> {
      Self::ALL.into_iter().find(|part| part.key() == key)
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
   Fill,
   Start,
   Center,
   End,
}

impl Hold {
   pub const ALL: [Self; 4] = [Self::Fill, Self::Start, Self::Center, Self::End];

   pub const fn key(self) -> &'static str {
      match self {
         Self::Fill => "0",
         Self::Start => "1",
         Self::Center => "2",
         Self::End => "3",
      }
   }

   pub fn from_key(key: &str) -> Option<Self> {
      Self::ALL.into_iter().find(|hold| hold.key() == key)
   }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Position {
   Usual,
   Docked {
      edge:   Edge,
      hold:   Hold,
      size:   f32,
      length: f32,
   },
   Free {
      across: f32,
      down:   f32,
      wide:   f32,
      tall:   f32,
   },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
   pub part:     Part,
   pub position: Position,
   pub hidden:   bool,
   pub round:    Option<f32>,
   pub picture:  Option<Background>,
}

fn tidy(value: f32, least: f32, most: f32) -> f32 {
   if value.is_finite() {
      ((value * 10.0).round() / 10.0).clamp(least, most)
   } else {
      least
   }
}

impl Position {
   pub fn tidied(self) -> Self {
      match self {
         Self::Usual => Self::Usual,
         Self::Docked {
            edge,
            hold,
            size,
            length,
         } => {
            Self::Docked {
               edge,
               hold,
               size: tidy(size, 0.0, SIZE_MOST),
               length: tidy(length, SHARE_LEAST, SHARE_MOST),
            }
         },
         Self::Free {
            across,
            down,
            wide,
            tall,
         } => {
            let wide = tidy(wide, SHARE_LEAST, SHARE_MOST);
            let tall = tidy(tall, SHARE_LEAST, SHARE_MOST);
            Self::Free {
               across: tidy(across, 0.0, SHARE_MOST - wide),
               down: tidy(down, 0.0, SHARE_MOST - tall),
               wide,
               tall,
            }
         },
      }
   }

   fn code(self) -> String {
      let tenths = |values: &[f32]| {
         values
            .iter()
            .map(|value| format!("{:.0}", value * 10.0))
            .collect::<Vec<_>>()
            .join(",")
      };
      match self {
         Self::Usual => "u".to_owned(),
         Self::Docked {
            edge,
            hold,
            size,
            length,
         } => {
            let edge = Edge::ALL
               .iter()
               .position(|known| *known == edge)
               .unwrap_or(0);
            format!("d{edge}{},{}", hold.key(), tenths(&[size, length]))
         },
         Self::Free {
            across,
            down,
            wide,
            tall,
         } => format!("f{}", tenths(&[across, down, wide, tall])),
      }
   }

   fn from_code(code: &str) -> Option<Self> {
      let numbers = |list: &str| {
         list
            .split(',')
            .map(|number| {
               number
                  .parse::<u16>()
                  .ok()
                  .map(|number| f32::from(number) / 10.0)
            })
            .collect::<Option<Vec<_>>>()
      };
      let found = match (code.get(..1)?, code.get(1..)?) {
         ("u", "") => Self::Usual,
         ("d", rest) => {
            let (sides, list) = rest.split_once(',')?;
            let mut sides = sides.chars();
            let edge = sides.next()?.to_digit(10)?;
            let edge = *Edge::ALL.get(usize::try_from(edge).ok()?)?;
            let hold = Hold::from_key(sides.as_str())?;
            let [size, length] = numbers(list)?[..] else {
               return None;
            };
            Self::Docked {
               edge,
               hold,
               size,
               length,
            }
         },
         ("f", list) => {
            let [across, down, wide, tall] = numbers(list)?[..] else {
               return None;
            };
            Self::Free {
               across,
               down,
               wide,
               tall,
            }
         },
         _ => return None,
      };
      Some(found.tidied())
   }
}

impl Piece {
   pub const fn new(part: Part) -> Self {
      Self {
         part,
         position: Position::Usual,
         hidden: false,
         round: None,
         picture: None,
      }
   }

   pub fn changes_nothing(&self) -> bool {
      *self == Self::new(self.part)
   }

   pub fn tidied(mut self) -> Self {
      self.position = self.position.tidied();
      self.round = self
         .round
         .map(|round| round.round().clamp(0.0, CORNERS_MOST));
      self
   }

   fn code(&self, pictures: bool) -> String {
      let round = self
         .round
         .map_or_else(String::new, |round| format!("{round:.0}"));
      let picture = self
         .picture
         .as_ref()
         .filter(|_| pictures)
         .map_or_else(String::new, Background::code);
      format!(
         "{}:{}:{}:{round}:{picture}",
         self.part.key(),
         self.position.code(),
         u8::from(self.hidden),
      )
   }

   fn from_code(code: &str) -> Option<Self> {
      let mut fields = code.split(':');
      let part = Part::from_key(fields.next()?)?;
      let position = Position::from_code(fields.next()?)?;
      let hidden = match fields.next()? {
         "0" => false,
         "1" => true,
         _ => return None,
      };
      let round = match fields.next()? {
         "" => None,
         round => {
            let round = f32::from(round.parse::<u16>().ok()?);
            Some((round <= CORNERS_MOST).then_some(round)?)
         },
      };
      let picture = match fields.next()? {
         "" => None,
         picture => Some(Background::from_code(picture)?),
      };
      fields.next().is_none().then_some(Self {
         part,
         position,
         hidden,
         round,
         picture,
      })
   }
}

impl Part {
   pub const fn rank(self) -> usize {
      match self {
         Self::TitleBar => 0,
         Self::Servers => 1,
         Self::Channels => 2,
         Self::Panel => 3,
         Self::Members => 4,
         Self::Chat => 5,
         Self::MessageBox => 6,
      }
   }
}

pub fn tidied(pieces: Vec<Piece>) -> Vec<Piece> {
   let mut kept = Vec::<Piece>::new();
   for piece in pieces.into_iter().map(Piece::tidied) {
      if kept.iter().all(|known| known.part != piece.part) {
         kept.push(piece);
      }
   }
   if kept.iter().all(Piece::changes_nothing) {
      kept.clear();
   }
   kept
}

pub fn code(pieces: &[Piece], pictures: bool) -> String {
   let changes = |piece: &Piece| {
      let mut shown = piece.clone();
      shown.picture = shown.picture.filter(|_| pictures);
      !shown.changes_nothing()
   };
   if !pieces.iter().any(changes) {
      return String::new();
   }
   pieces
      .iter()
      .map(|piece| piece.code(pictures))
      .collect::<Vec<_>>()
      .join(";")
}

pub fn from_code(code: &str) -> Option<Vec<Piece>> {
   let pieces = code
      .split(';')
      .map(Piece::from_code)
      .collect::<Option<Vec<_>>>()?;
   let count = pieces.len();
   let pieces = tidied(pieces);
   (pieces.len() == count).then_some(pieces)
}
