use std::fmt::LowerHex;

use misstep::Report;
use phoenix_sigs::{
   Found,
   MACOS_MALLOC,
   MACOS_REEXEC,
   file::Machine,
   index::Index,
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
      println!("{mark}  {name:<20} {text}");
   }
}

fn hex(addr: impl LowerHex) -> String {
   format!("{addr:#x}")
}

fn needs<'f, T>(found: &'f Found<T>, what: &str) -> Found<&'f T> {
   found.as_ref().map_err(|_| format!("needs {what}"))
}

pub fn named(ix: &Index<'_>, part: &str) {
   let mut results = Results::default();
   for locator in LOCATORS
      .iter()
      .filter(|locator| locator.name.contains(part))
   {
      results.add(locator.name, (locator.run)(ix));
   }
}

pub fn everything(ix: &Index<'_>, machine: Machine, mac: bool) -> misstep::Result<()> {
   let mut results = Results::default();
   let registry = ix.registry();
   results.add(
      "gateway registry",
      registry
         .clone()
         .map(|registry| format!("{} events", registry.iter().count())),
   );
   results.add(
      "handler ok word",
      registry
         .and_then(|registry| registry.ok_word(ix.image, ix.isa))
         .map(hex),
   );

   let x86 = machine == Machine::X86_64;
   let arm = machine == Machine::Aarch64 && !ix.image.find_data(DESKTOP_APP).is_empty();
   if x86 || arm {
      start(&mut results, ix, x86, mac);
      network(&mut results, ix, x86);
      windows(&mut results, ix, x86);
   }
   if !mac && !ix.image.has_pdata() {
      results.add(
         "wayland frame",
         locate::wayland_frame(ix).map(|found| format!("{found:x?}")),
      );
      results.add(
         "primary display",
         locate::linux_primary_display(ix).map(|found| format!("{found:x?}")),
      );
   }
   for locator in LOCATORS {
      results.add(locator.name, (locator.run)(ix));
   }
   match results.missed {
      0 => Ok(()),
      missed => Err(Report::msg(format!("{missed} locators missed this build"))),
   }
}

fn start(results: &mut Results, ix: &Index<'_>, x86: bool, mac: bool) {
   let windows = ix.image.has_pdata();
   if windows && x86 {
      results.add(
         "Windows restart",
         locate::windows_restart_script(ix.image).map(|found| hex(found.at)),
      );
   }
   if mac {
      results.add(
         "relaunch",
         macos::relaunch(ix).map(|found| format!("{found:x?}")),
      );
   }
   if mac && !x86 {
      for (name, text, without) in [
         (
            "malloc re-exec",
            MACOS_REEXEC,
            "the loader waits for a restart this build never does",
         ),
         (
            "malloc settings",
            MACOS_MALLOC,
            "the loader can't tell a start that never restarts",
         ),
      ] {
         let place = ix.image.find_data(text.as_bytes()).first().copied();
         results.add(name, place.map(hex).ok_or_else(|| without.to_owned()));
      }
      let pages = macos::pages_under_frame(ix).map(|found| {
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
      results.add("pages under frame", pages);
   }
   results.add(
      "access enforced",
      locate::access_enforced_patches(ix).map(|found| format!("{found:x?}")),
   );
   if !mac && !windows {
      let name = if x86 { "va scaler lookup" } else { "va scaler" };
      results.add(name, video::va_scaler(ix).map(|skip| hex(skip.site)));
   }
}

fn network(results: &mut Results, ix: &Index<'_>, x86: bool) {
   let http = http::http_transport(ix);
   let http = http.as_ref().map_err(Clone::clone);
   let transport = http.clone().and_then(|http| {
      if x86 {
         locate::entry_moved(ix.image, http.send_fn)?;
      }
      let (sends, polls) = (http.send_slots.len(), http.poll_slots.len());
      let (send, poll) = (http.send_fn, http.poll_fn);
      Ok(format!(
         "send {send:#x} ({sends} slots), poll {poll:#x} ({polls} slots), request {:x?}",
         http.request
      ))
   });
   results.add("http transport", transport);
   let responses = http.clone().and_then(|http| {
      let layout = http
         .response
         .as_ref()
         .map_err(|err| format!("{:#x} {err}", http.poll_fn))?;
      Ok(format!("{:#x} {layout:x?}", http.poll_fn))
   });
   results.add("http responses", responses);
   let requests = http
      .clone()
      .and_then(|http| http::plugin_requests(ix, http));
   results.add(
      "plugin requests",
      requests.map(|found| format!("{found:x?}")),
   );
   let send = gateway::send(ix).map(|send| {
      format!(
         "{:#x} ({} slots, ok {:#x})",
         send.start_send_fn,
         send.start_send_slots.len(),
         send.ok_tag
      )
   });
   results.add("gateway send", send);
   let observers = gateway::dispatch_observers(ix);
   results.add(
      "dispatch observers",
      observers.map(|found| format!("register {:#x}, lock {:#x}", found.register, found.lock)),
   );
   if x86 {
      let memory = http.and_then(|http| {
         match (http.host_alloc, http.host_dealloc) {
            (Some(alloc), Some(dealloc)) => Ok(format!("alloc {alloc:#x}, dealloc {dealloc:#x}")),
            (alloc, dealloc) => Err(format!("alloc {alloc:x?}, dealloc {dealloc:x?}")),
         }
      });
      results.add("host allocator", memory);
   }
}

fn dialog_text(found: &modal::Modal) -> String {
   let places = [
      ("backdrop", found.overlay_render),
      ("backdrop args", found.overlay_args),
      ("new", found.modal_new),
      ("into any", found.modal_into_any),
      ("child", found.modal_child_div),
      ("footer button", found.modal_footer_button),
      ("div id", found.div_id),
   ];
   let places: Vec<String> = places
      .iter()
      .map(|(name, addr)| format!("{name} {addr:#x}"))
      .collect();
   let (scope, push) = (found.overlay_scope, &found.vec_push_any);
   format!(
      "{}, scope {scope:x?}, push {push:x?}, {:x?}, {:x?}",
      places.join(", "),
      found.dismiss,
      found.layout
   )
}

fn windows(results: &mut Results, ix: &Index<'_>, x86: bool) {
   let builders = gpui::gpui(ix);
   let builders = needs(&builders, "the GPUI builders");
   if !x86 {
      let memory = builders
         .clone()
         .and_then(|gpui| http::host_allocator(ix, gpui.alloc_or_oom));
      results.add(
         "host allocator",
         memory.map(|(alloc, dealloc)| format!("alloc {alloc:#x}, dealloc {dealloc:#x}")),
      );
   }
   let layouts = builders
      .clone()
      .and_then(|gpui| gpui_layout::gpui_layouts(ix, gpui));
   results.add(
      "gpui layouts",
      layouts
         .as_ref()
         .map(|found| format!("{found:x?}"))
         .map_err(Clone::clone),
   );
   let layouts = needs(&layouts, "the GPUI layouts");

   let pictures = layouts
      .clone()
      .and_then(|layouts| image::img_builders(ix, layouts.div.interactivity_size));
   results.add("img builders", pictures.map(|found| format!("{found:x?}")));
   let dialog = builders
      .clone()
      .and_then(|gpui| modal::modal(ix, gpui.div_into_any, &layouts.clone()?.div));
   results.add("native modal", dialog.map(|found| dialog_text(&found)));
   let clicks = layouts
      .clone()
      .and_then(|layouts| modal::dismiss(ix, &layouts.div));
   if !x86 {
      results.add(
         "mouse down",
         clicks
            .as_ref()
            .map(|found| format!("{found:x?}"))
            .map_err(Clone::clone),
      );
   }
   let blocking = clicks.and_then(|clicks| {
      modal::hitbox_behavior(ix, &layouts.clone()?.div, clicks.mouse_down_listeners)
   });
   results.add(
      "hitbox behavior",
      blocking.map(|found| format!("{found:x?}")),
   );

   if x86 {
      only_x86(results, ix, builders, layouts);
   } else {
      results.add(
         "scale fade",
         scale_fade::scale_fade(ix).map(|found| format!("{found:x?}")),
      );
      results.add(
         "message json",
         message::message_writer(ix).map(|found| format!("{found:x?}")),
      );
   }
}

fn only_x86(
   results: &mut Results,
   ix: &Index<'_>,
   builders: Found<&gpui::Gpui>,
   layouts: Found<&GpuiLayout>,
) {
   results.add(
      "style offsets",
      layouts
         .clone()
         .map(|layouts| format!("{:x?}", layouts.style)),
   );
   let hover = builders.and_then(|gpui| gpui::hover_style(ix, gpui, layouts?));
   results.add("hover style", hover.map(|found| format!("{found:x?}")));
   results.add(
      "icon names",
      menu::icon_names(ix.image).map(|names| format!("{} names", names.len())),
   );
   let header = header::message_header(ix);
   let name =
      needs(&header, "the message header").and_then(|header| header::name_style(ix, header));
   results.add("header name style", name.map(|found| format!("{found:x?}")));
}
