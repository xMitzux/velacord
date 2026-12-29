use crate::{
   index::CodeMap,
   locate::{
      metallib,
      spirv,
   },
};

struct Field {
   name:  &'static str,
   wgsl:  &'static str,
   metal: &'static str,
   at:    u32,
}

const fn field(at: u32, name: &'static str, wgsl: &'static str, metal: &'static str) -> Field {
   Field {
      name,
      wgsl,
      metal,
      at,
   }
}

const BOUNDS: &str = "struct Bounds_ScaledPixels";
const MASK: &str = "struct ContentMask_ScaledPixels";
const CORNERS: &str = "struct Corners_ScaledPixels";

pub(super) struct Shape {
   header: &'static [u8],
   entry:  &'static [u8],
   fields: &'static [Field],
}

pub(super) const QUAD: Shape = Shape {
   header: b"struct Quad {",
   entry:  b"vs_quad",
   fields: &[
      field(0, "order", "u32", "DrawOrder"),
      field(4, "border_style", "u32", "enum BorderStyle"),
      field(8, "bounds", "Bounds", BOUNDS),
      field(24, "content_mask", "Bounds", MASK),
      field(40, "background", "Background", "struct Background"),
      field(112, "border_color", "Hsla", "struct Hsla"),
      field(128, "corner_radii", "Corners", CORNERS),
      field(144, "border_widths", "Edges", "struct Edges_ScaledPixels"),
   ],
};

pub(super) const SHADOW: Shape = Shape {
   header: b"struct Shadow {",
   entry:  b"vs_shadow",
   fields: &[
      field(0, "order", "u32", "DrawOrder"),
      field(4, "blur_radius", "f32", "ScaledPixels"),
      field(8, "bounds", "Bounds", BOUNDS),
      field(24, "corner_radii", "Corners", CORNERS),
      field(40, "content_mask", "Bounds", MASK),
      field(56, "color", "Hsla", "struct Hsla"),
      field(72, "shape_bounds", "Bounds", BOUNDS),
      field(88, "shape_corner_radii", "Corners", CORNERS),
      field(104, "inset", "u32", "PaddedBool32"),
      field(108, "pad", "u32", "uint32_t"),
   ],
};

impl Shape {
   pub(super) fn is_confirmed(&self, ix: &CodeMap<'_>) -> bool {
      let named = self
         .fields
         .iter()
         .map(|field| (field.name.as_bytes(), field.at));
      let named = named.collect::<Vec<_>>();
      let offsets = named.iter().map(|&(_, at)| at).collect::<Vec<_>>();
      self.is_declared(ix)
         || is_reflected(ix, &named)
         || metallib::reflects(ix.image, &named)
         || spirv::reflects(ix.image, self.entry, &offsets)
   }

   fn is_declared(&self, ix: &CodeMap<'_>) -> bool {
      const LONGEST: usize = 0x400;
      let fields = self.fields.iter();
      let wgsl = fields
         .clone()
         .map(|field| format!("{}: {}", field.name, field.wgsl));
      let metal = fields.map(|field| format!("{} {};", field.metal, field.name));
      let known = [wgsl.collect::<Vec<_>>(), metal.collect()];
      let sources = ix.text(self.header).into_iter();
      let mut sources = sources.filter_map(|at| ix.image.read(at, LONGEST));
      sources.any(|source| {
         let source = String::from_utf8_lossy(source);
         let Some((declared, _)) = source.split_once('}') else {
            return false;
         };
         let lines = declared.lines().skip(1).map(|line| {
            let code = line.split_once("//").map_or(line, |(code, _)| code);
            code.trim().trim_end_matches(',')
         });
         let lines = lines.filter(|line| !line.is_empty()).collect::<Vec<_>>();
         known.iter().any(|known| lines == *known)
      })
   }
}

fn is_reflected(ix: &CodeMap<'_>, fields: &[(&[u8], u32)]) -> bool {
   const LARGEST: usize = 0x1_0000;
   const WORDS: usize = 3;
   ix.text(b"RDEF").into_iter().any(|tag| {
      let size = ix.image.read_u32(tag + 4).map(usize::try_from);
      let Some(Ok(size @ ..=LARGEST)) = size else {
         return false;
      };
      let chunk = ix.image.read(tag + 8, size).unwrap_or_default();
      let words = chunk.as_chunks::<4>().0.iter();
      let words = words
         .map(|word| u32::from_le_bytes(*word))
         .collect::<Vec<_>>();
      let names = |at: u32, name: &[u8]| {
         let text = usize::try_from(at).ok().and_then(|at| chunk.get(at..));
         let rest = text.and_then(|text| text.strip_prefix(name));
         rest.is_some_and(|rest| rest.first() == Some(&0))
      };
      words.windows(WORDS * fields.len()).any(|declared| {
         let declared = declared.as_chunks::<WORDS>().0.iter();
         let mut pairs = declared.zip(fields);
         pairs.all(|(&[name_at, _, at], &(name, disp))| at == disp && names(name_at, name))
      })
   })
}
