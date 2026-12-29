use std::collections::HashMap;

use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      LITERAL_REACH,
      Line,
      Native,
      Op,
      Reg,
      flow::{
         self,
         Val,
      },
      op,
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GifPicker {
   pub search_bar: usize,
   pub header_row: Option<usize>,
}

const SEARCH: &[u8] = b"gif-search";
const SHARED: usize = 1000;

pub fn gif_picker(ix: &CodeMap<'_>) -> Found<GifPicker> {
   let searches = ix.literal(SEARCH);
   let with_bar = searches.filter(|func| SearchBar::locate(ix, func).is_ok());
   let render = with_bar.one("GIF picker render").or_else(|_| {
      let favorites = ix.literal(b"FAVORITE_GIF_CATEGORIES_EMPTY_CATEGORY");
      ix.literal(SEARCH).and(&favorites).one("GIF picker render")
   })?;
   let bar = SearchBar::locate(ix, &render)?;
   let header_row = bar.is_child.then(|| header_row(ix, &render, bar.func));
   Ok(GifPicker {
      search_bar: bar.func,
      header_row: header_row.transpose()?,
   })
}

pub fn gif_send(ix: &CodeMap<'_>) -> Found<usize> {
   const SPANS: [&[u8]; 2] = [
      b"<discord_desktop_chat::chat::pane::ChatPaneView as \
        discord_desktop_chat::chat::pane_pickers::PanePickers>::chat_send_gif_link::{{closure}}",
      b"::chat_send_gif_link::{{closure}}",
   ];
   let [exact, short] = SPANS.map(|span| ix.literal(span).one("GIF send span"));
   let update = exact.or(short)?.callers().one("GIF send update")?;
   Ok(update.callers().one("GIF send")?.start)
}

struct SearchBar {
   func:     usize,
   is_child: bool,
}

impl SearchBar {
   fn locate(ix: &CodeMap<'_>, render: &Func<'_>) -> Found<Self> {
      const WRAPPER: usize = 3;
      let calls = render.calls_at();
      let last = |callee: usize| {
         calls
            .iter()
            .rfind(|call| call.1 == callee)
            .map(|call| call.0)
      };
      let shared = calls
         .iter()
         .map(|&(_, callee)| callee)
         .settled()
         .into_iter();
      let shared = shared.filter(|&callee| is_shared_with_child(ix, render, &calls, callee));
      let (mut children, mut builders) = (Vec::new(), Vec::new());
      for callee in shared {
         let inside = ix.function(callee).map_or(0, |func| straight_calls(&func));
         let Some(site) = last(callee).filter(|_| inside > 0) else {
            continue;
         };
         let group = if inside <= WRAPPER {
            &mut children
         } else {
            &mut builders
         };
         group.push((site, callee));
      }
      let first = children.iter().min();
      let before = builders
         .iter()
         .filter(|builder| first.is_none_or(|child| builder.0 < child.0));
      let before = before.copied().collect::<Vec<_>>();
      let builders = if before.is_empty() { builders } else { before };
      let (built, builder) = builders.into_iter().single("GIF search bar")?;
      let child = children.into_iter().filter(|child| child.0 > built).max();
      Ok(Self {
         func:     child.map_or(builder, |(_, child)| child),
         is_child: child.is_some(),
      })
   }
}

fn is_shared_with_child(
   ix: &CodeMap<'_>,
   render: &Func<'_>,
   calls: &[(usize, usize)],
   callee: usize,
) -> bool {
   let sites = ix.call_sites(callee);
   if sites.len() != 2 {
      return false;
   }
   let users = sites.into_iter().filter_map(|site| ix.function(site));
   let Some(other) = users.filter(|func| func.start != render.start).lone() else {
      return false;
   };
   other.callers().iter().any(|caller| {
      caller.start == render.start
         || calls.iter().any(|&(_, callee)| callee == caller.start)
         || caller.callers().starts_with(render.start)
   })
}

fn straight_calls(func: &Func<'_>) -> usize {
   let steps = func.flat_steps();
   let leaves = |op: Op| {
      let outside = |target| !(func.start..func.end).contains(&target);
      op == Op::Ret || matches!(op, Op::Jump(target) if outside(target))
   };
   let straight = steps.iter().take_while(|step| !leaves(step.op));
   straight.filter(|step| step.op.callee().is_some()).count()
}

const fn stack(value: Val) -> Option<isize> {
   if let Val::Stack(at) = value {
      Some(at)
   } else {
      None
   }
}

#[derive(Clone, Copy, Default)]
struct Held {
   input:  bool,
   joined: bool,
   bar:    bool,
}

fn header_row(ix: &CodeMap<'_>, render: &Func<'_>, bar: usize) -> Found<usize> {
   let calls = render.calls_at();
   let last = calls.iter().rposition(|&(_, callee)| callee == bar);
   let (before, after) = calls.split_at(last.map_or(0, |at| at + 1));
   let &(bar, _) = before
      .last()
      .ok_or("the render doesn't call its GIF search bar")?;
   let body = render.flat_body();
   let call_at = |site: usize| body.find(site).filter(|&at| flow::calls(&body.steps[at]));
   let bar = call_at(bar).ok_or("the GIF search bar's call does not decode")?;
   let takes_local = |site: usize| {
      let line = call_at(site).and_then(|at| body.line(at));
      line.is_some_and(|line| stack(line.after_slot(1)).is_some())
   };
   let children = after.iter().filter(|&&(site, _)| takes_local(site));
   let mut children = children.filter(|&&(_, callee)| !is_imported(ix, callee));
   let &(_, child) = children
      .find(|&&(_, callee)| ix.call_sites(callee).len() >= SHARED)
      .ok_or("no Div::child after the GIF search bar")?;

   let joined = || {
      let load = body.find(input_load(ix, render)?)?;
      let mut lines = body.lines().skip(load);
      let mut held = HashMap::<isize, Held>::new();
      let input = lines.find(|line| flow::calls(line.step))?;
      held.entry(stack(input.slot())?).or_default().input = true;
      for line in lines {
         if let Some((to, from)) = copied(ix, &line) {
            if let Some(to) = to {
               let from = from
                  .and_then(|from| held.get(&from))
                  .copied()
                  .unwrap_or_default();
               held.insert(to, Held { bar: false, ..from });
            }
            continue;
         }
         if !flow::calls(line.step) {
            continue;
         }
         let handed = |at: isize| held.get(&at).copied().unwrap_or_default();
         if line.op().callee() == Some(child)
            && let Some(row) = stack(line.after_slot(1)).map(handed)
            && row.input
         {
            let is_header = line.at < bar || ix.isa == Isa::Aarch64 && row.joined;
            let inside = (render.start..render.end).contains(&line.step.at);
            return (is_header && inside).then_some(line.step.at);
         }
         let Some(out) = stack(line.slot()) else {
            continue;
         };
         let given = [0, 1, 2].map(|index| stack(line.after_slot(index)));
         let given = given.into_iter().flatten().filter(|&at| at != out);
         let given = given.map(handed).collect::<Vec<_>>();
         let input = given.iter().any(|from| from.input);
         held.insert(out, Held {
            input,
            joined: input && given.iter().any(|from| from.joined || from.bar),
            bar: line.at == bar,
         });
      }
      None
   };
   if let Some(site) = joined() {
      return Ok(site);
   }
   let mut later = after.iter().filter(|&&(_, callee)| callee == child).skip(1);
   let row = later.next().map(|&(site, _)| site);
   row.ok_or_else(|| "no GIF header row after the search bar".to_owned())
}

fn input_load(ix: &CodeMap<'_>, render: &Func<'_>) -> Option<usize> {
   let loads = ix.text(SEARCH).into_iter().flat_map(|text| {
      let loads = ix.loads_of(text.saturating_sub(LITERAL_REACH)..text + 1);
      let closest = loads.iter().map(|&(_, target)| target).max();
      loads
         .into_iter()
         .filter(move |&(_, target)| Some(target) == closest)
   });
   let sites = loads.map(|(site, _)| site);
   sites
      .filter(|site| (render.start..render.end).contains(site))
      .min()
}

fn copied(ix: &CodeMap<'_>, line: &Line<'_>) -> Option<(Option<isize>, Option<isize>)> {
   const RDI_RSI: [Reg; 2] = [7, 6];
   if matches!(line.step.native, Native::X86(iced_x86::Mnemonic::Movsb)) {
      return Some(RDI_RSI.map(|reg| stack(line.reg(reg))).into());
   }
   let callee = line.op().callee()?;
   let (to, from) = (stack(line.arg(0)), stack(line.arg(1)));
   let sized = to.is_some() && from.is_some() && matches!(line.arg(2), Val::Imm(_));
   let is_memcpy = || {
      if ix.isa == Isa::Aarch64 {
         is_imported(ix, callee)
      } else {
         ix.call_sites(callee).len() >= SHARED
      }
   };
   (ix.is_block_copy(callee) || sized && is_memcpy()).then_some((to, from))
}

fn is_imported(ix: &CodeMap<'_>, mut target: usize) -> bool {
   const STUB_STEPS: usize = 3;
   const MOST_HOPS: usize = 3;
   let leaves = |step: &op::Step| matches!(step.native, Native::Arm64(Insn::Br { .. }));
   (0..MOST_HOPS).any(|_| {
      let stub = op::decode_head(
         ix.image,
         ix.isa,
         target,
         target + STUB_STEPS * 4,
         STUB_STEPS,
      );
      if let Some(Op::Jump(next)) = stub.first().map(|step| step.op)
         && next != target
      {
         target = next;
         return false;
      }
      stub.iter().any(leaves)
   })
}
