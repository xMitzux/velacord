use std::fmt::LowerHex;

use misstep::Report;
use phoenix_sigs::{
   Found,
   MAC_MALLOC,
   MAC_RESTART,
   file::Machine,
   index::CodeMap,
   locate::{
      self,
      LOCATORS,
      gateway,
      gpui,
      gpui_layout::{
         self,
         GpuiLayout,
      },
      header,
      http,
      image,
      macos,
      menu,
      message,
      modal,
      scale_fade,
      video,
   },
};

const DESKTOP_APP: &[u8] = b"discord_desktop_chat::";

#[derive(Default)]
struct Results {
   missed: usize,
}

impl Results {
   fn add(&mut self, name: &str, found: Found<String>) {
      let (mark, text) = match found {
         Ok(text) => ("ok  ", text),
         Err(why) => {
            self.missed += 1;
            ("MISS", why)
         },
      };
      println!("{mark}  {name:<36} {text}");
   }
}

fn hex(addr: impl LowerHex) -> String {
   format!("{addr:#x}")
}

fn needs<'f, T>(found: &'f Found<T>, what: &str) -> Found<&'f T> {
   found.as_ref().map_err(|_| format!("waits for {what}"))
}

pub fn named(ix: &CodeMap<'_>, part: &str) {
   let mut results = Results::default();
   for locator in LOCATORS
      .iter()
      .filter(|locator| locator.name.contains(part))
   {
      results.add(locator.name, (locator.run)(ix));
   }
}

pub fn everything(ix: &CodeMap<'_>, machine: Machine, mac: bool) -> misstep::Result<()> {
   let mut results = Results::default();
   let registry = ix.registry();
   results.add(
      "gateway: list of events",
      registry
         .clone()
         .map(|registry| format!("{} events", registry.iter().count())),
   );
   results.add(
      "gateway: answer that means ok",
      registry
         .and_then(|registry| registry.word_for_ok(ix.image, ix.isa))
         .map(hex),
   );

   let x86 = machine == Machine::X86_64;
   let arm = machine == Machine::Aarch64 && !ix.image.search_data(DESKTOP_APP).is_empty();
   if x86 || arm {
      start(&mut results, ix, x86, mac);
      network(&mut results, ix, x86);
      windows(&mut results, ix, x86);
   }
   if !mac && !ix.image.has_pdata() {
      results.add(
         "window: frame on wayland",
         locate::frame_on_wayland(ix).map(|found| format!("{found:x?}")),
      );
      results.add(
         "window: main screen",
         locate::main_screen(ix).map(|found| format!("{found:x?}")),
      );
   }
   for locator in LOCATORS {
      results.add(locator.name, (locator.run)(ix));
   }
   match results.missed {
      0 => Ok(()),
      missed => {
         Err(Report::msg(format!(
            "{missed} places weren't found on this build"
         )))
      },
   }
}

fn start(results: &mut Results, ix: &CodeMap<'_>, x86: bool, mac: bool) {
   let windows = ix.image.has_pdata();
   if windows && x86 {
      results.add(
         "start: restart on windows",
         locate::script_on_windows(ix.image).map(|found| hex(found.at)),
      );
   }
   if mac {
      results.add(
         "start: restart on mac",
         macos::relaunch(ix).map(|found| format!("{found:x?}")),
      );
   }
   if mac && !x86 {
      for (name, text, without) in [
         (
            "start: second start for malloc",
            MAC_RESTART,
            "here nobody restarts, but the loader would wait for it",
         ),
         (
            "start: options of malloc",
            MAC_MALLOC,
            "the loader can't tell a start that never restarts",
         ),
      ] {
         let place = ix.image.search_data(text.as_bytes()).first().copied();
         results.add(name, place.map(hex).ok_or_else(|| without.to_owned()));
      }
      let pages = macos::shows_pages_below(ix).map(|found| {
         match found {
            macos::UnderFrame::Getter(func) => hex(func),
            macos::UnderFrame::Reads(patches) => {
               format!(
                  "inlined, read at {:x?}",
                  patches.iter().map(|patch| patch.site).collect::<Vec<_>>()
               )
            },
         }
      });
      results.add("window: frame around the pages", pages);
   }
   results.add(
      "access: checks that say no",
      locate::access_enforced_patches(ix).map(|found| format!("{found:x?}")),
   );
   if !mac && !windows {
      let name = if x86 {
         "video: search for the va scaler"
      } else {
         "video: va scaler"
      };
      results.add(name, video::scaler_for_va(ix).map(|skip| hex(skip.site)));
   }
}

fn network(results: &mut Results, ix: &CodeMap<'_>, x86: bool) {
   let http = http::transport_for_http(ix);
   let http = http.as_ref().map_err(Clone::clone);
   let transport = http.clone().and_then(|http| {
      if x86 {
         locate::entry_bytes_to_move(ix.image, http.send.func)?;
      }
      let (sends, polls) = (http.send.slots.len(), http.poll.slots.len());
      let (send, poll) = (http.send.func, http.poll.func);
      Ok(format!(
         "sent by {send:#x} ({sends} slots), polled by {poll:#x} ({polls} slots), asked with {:x?}",
         http.request
      ))
   });
   results.add("requests: way out", transport);
   let responses = http.clone().and_then(|http| {
      let layout = http
         .response
         .as_ref()
         .map_err(|err| format!("{:#x} {err}", http.poll.func))?;
      Ok(format!("{:#x} {layout:x?}", http.poll.func))
   });
   results.add("requests: way back", responses);
   let requests = http
      .clone()
      .and_then(|http| http::requests_by_plugins(ix, http));
   results.add(
      "requests: sent for plugins",
      requests.map(|found| format!("{found:x?}")),
   );
   let send = gateway::send(ix).map(|send| {
      format!(
         "{:#x} with {} slots, fine when {:#x}",
         send.send,
         send.slots.len(),
         send.sent
      )
   });
   results.add("gateway: way out", send);
   let observers = gateway::dispatch_watch(ix);
   results.add(
      "gateway: watchers",
      observers.map(|found| {
         format!(
            "registers at {:#x}, locks at {:#x}",
            found.register, found.lock
         )
      }),
   );
   if x86 {
      let memory = http.and_then(|http| {
         match (http.heap.alloc, http.heap.free) {
            (Some(alloc), Some(dealloc)) => {
               Ok(format!("allocates at {alloc:#x}, frees at {dealloc:#x}"))
            },
            (alloc, dealloc) => Err(format!("allocates at {alloc:x?}, frees at {dealloc:x?}")),
         }
      });
      results.add("memory: allocator", memory);
   }
}

fn dialog_text(found: &modal::Modal) -> String {
   let places = [
      ("backdrop", found.overlay.draw),
      ("backdrop args", found.overlay.args),
      ("new", found.window.make),
      ("into any", found.window.finish),
      ("child", found.window.hold),
      ("footer button", found.window.add),
      ("div id", found.name_div),
   ];
   let places: Vec<String> = places
      .iter()
      .map(|(name, addr)| format!("{name} {addr:#x}"))
      .collect();
   let (scope, push) = (found.overlay.scope, &found.push);
   format!(
      "{}, scope {scope:x?}, push {push:x?}, {:x?}, {:x?}",
      places.join(", "),
      found.dismiss,
      found.places
   )
}

fn windows(results: &mut Results, ix: &CodeMap<'_>, x86: bool) {
   let builders = gpui::gpui(ix);
   let builders = needs(&builders, "what GPUI builds with");
   if !x86 {
      let memory = builders
         .clone()
         .and_then(|gpui| http::allocator_of_discord(ix, gpui.alloc));
      results.add(
         "memory: allocator",
         memory.map(|(alloc, dealloc)| format!("allocates at {alloc:#x}, frees at {dealloc:#x}")),
      );
   }
   let layouts = builders
      .clone()
      .and_then(|gpui| gpui_layout::all_shapes(ix, gpui));
   results.add(
      "gpui: sizes and fields",
      layouts
         .as_ref()
         .map(|found| format!("{found:x?}"))
         .map_err(Clone::clone),
   );
   let layouts = needs(&layouts, "how GPUI lays things out");

   let pictures = layouts
      .clone()
      .and_then(|layouts| image::img_parts(ix, layouts.div.interactivity.bytes));
   results.add(
      "gpui: image nodes",
      pictures.map(|found| format!("{found:x?}")),
   );
   let dialog = builders
      .clone()
      .and_then(|gpui| modal::modal(ix, gpui.div.finish, &layouts.clone()?.div));
   results.add(
      "dialog: own window",
      dialog.map(|found| dialog_text(&found)),
   );
   let clicks = layouts
      .clone()
      .and_then(|layouts| modal::dismiss(ix, &layouts.div));
   if !x86 {
      results.add(
         "mouse: pressed",
         clicks
            .as_ref()
            .map(|found| format!("{found:x?}"))
            .map_err(Clone::clone),
      );
   }
   let blocking = layouts
      .clone()
      .and_then(|layouts| modal::mouse_blocking(ix, &layouts.div));
   results.add(
      "mouse: kept from what's behind",
      blocking.map(|found| format!("{found:x}")),
   );
   let behavior = clicks
      .and_then(|clicks| modal::hitbox_behavior(ix, &layouts.clone()?.div, clicks.listeners.at));
   results.add(
      "mouse: what a box lets through",
      behavior.map(|found| format!("{found:x?}")),
   );

   if x86 {
      only_x86(results, ix, builders, layouts);
   } else {
      results.add(
         "dialog: growing in",
         scale_fade::scale_fade(ix).map(|found| format!("{found:x?}")),
      );
      results.add(
         "messages: from json",
         message::writer_to_message(ix).map(|found| format!("{found:x?}")),
      );
   }
}

fn only_x86(
   results: &mut Results,
   ix: &CodeMap<'_>,
   builders: Found<&gpui::Gpui>,
   layouts: Found<&GpuiLayout>,
) {
   results.add(
      "gpui: fields of a style",
      layouts
         .clone()
         .map(|layouts| format!("{:x?}", layouts.style)),
   );
   let hover = builders.and_then(|gpui| gpui::dress_hover(ix, gpui, layouts?));
   results.add(
      "gpui: style under the mouse",
      hover.map(|found| format!("{found:x?}")),
   );
   results.add(
      "icons: names",
      menu::names_of_icons(ix.image).map(|names| format!("{} names", names.len())),
   );
   let header = header::header_of_message(ix);
   let name =
      needs(&header, "the top of a message").and_then(|header| header::style_for_name(ix, header));
   results.add(
      "names: style in a header",
      name.map(|found| format!("{found:x?}")),
   );
}
