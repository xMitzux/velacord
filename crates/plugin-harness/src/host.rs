use std::{
   collections::BTreeSet,
   fmt::{
      self,
      Display,
      Formatter,
   },
   str::FromStr,
};

use syn::{
   Attribute,
   Error,
   Expr,
   ExprLit,
   ImplItem,
   Item,
   Lit,
   Meta,
   Token,
   Type,
   punctuated::Punctuated,
};

const DESKTOP: &str = include_str!("../../runtime-desktop/src/desktop.rs");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Host {
   #[default]
   Linux,
   Macos,
   Windows,
}

impl Host {
   pub const ALL: [Self; 3] = [Self::Linux, Self::Macos, Self::Windows];

   #[must_use]
   pub const fn os(self) -> &'static str {
      match self {
         Self::Linux => "linux",
         Self::Macos => "macos",
         Self::Windows => "windows",
      }
   }

   #[must_use]
   pub const fn arch(self) -> &'static str {
      match self {
         Self::Linux | Self::Windows => "x86_64",
         Self::Macos => "aarch64",
      }
   }

   pub fn calls(self) -> Result<BTreeSet<String>, String> {
      let desktop = syn::parse_file(DESKTOP).map_err(|err| format!("desktop.rs: {err}"))?;
      let methods = desktop
         .items
         .iter()
         .find_map(platform_methods)
         .ok_or("desktop.rs has no `impl Platform for Desktop`")?;

      let mut calls = BTreeSet::new();
      for method in methods {
         if let ImplItem::Fn(method) = method {
            let name = method.sig.ident.to_string();
            if self
               .builds(&method.attrs)
               .map_err(|err| format!("desktop.rs, {name}: {err}"))?
            {
               calls.insert(name);
            }
         }
      }
      Ok(calls)
   }

   fn builds(self, attributes: &[Attribute]) -> syn::Result<bool> {
      for attribute in attributes {
         if attribute.path().is_ident("cfg") && !self.meets(&attribute.parse_args()?)? {
            return Ok(false);
         }
      }
      Ok(true)
   }

   fn meets(self, condition: &Meta) -> syn::Result<bool> {
      let name = condition.path().require_ident()?.to_string();
      let unknown = || Error::new_spanned(condition, "the harness does not know this condition");
      match condition {
         Meta::Path(_) => {
            match name.as_str() {
               "unix" => Ok(self != Self::Windows),
               "windows" => Ok(self == Self::Windows),
               "x86_desktop" => Ok(self.arch() == "x86_64"),
               "arm64_desktop" => Ok(self.arch() == "aarch64"),
               _ => Err(unknown()),
            }
         },
         Meta::NameValue(pair) => {
            let Expr::Lit(ExprLit {
               lit: Lit::Str(wanted),
               ..
            }) = &pair.value
            else {
               return Err(unknown());
            };
            match name.as_str() {
               "target_os" => Ok(self.os() == wanted.value()),
               "target_arch" => Ok(self.arch() == wanted.value()),
               _ => Err(unknown()),
            }
         },
         Meta::List(list) => {
            let parts = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
            let parts = parts
               .iter()
               .map(|part| self.meets(part))
               .collect::<syn::Result<Vec<bool>>>()?;
            match (name.as_str(), &parts[..]) {
               ("not", [part]) => Ok(!part),
               ("all", parts) => Ok(!parts.contains(&false)),
               ("any", parts) => Ok(parts.contains(&true)),
               _ => Err(unknown()),
            }
         },
      }
   }
}

fn platform_methods(item: &Item) -> Option<&[ImplItem]> {
   let Item::Impl(block) = item else {
      return None;
   };
   let Type::Path(of) = &*block.self_ty else {
      return None;
   };
   let (implemented, _) = block.trait_.as_ref()?;
   (implemented.is_ident("Platform") && of.path.is_ident("Desktop")).then_some(&block.items[..])
}

impl FromStr for Host {
   type Err = String;

   fn from_str(name: &str) -> Result<Self, String> {
      let named = Self::ALL.into_iter().find(|host| host.os() == name);
      named.ok_or_else(|| format!("{name} is not linux, macos or windows"))
   }
}

impl Display for Host {
   fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
      out.write_str(self.os())
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn meets(host: Host, condition: &str) -> Option<bool> {
      host.meets(&syn::parse_str(condition).unwrap()).ok()
   }

   #[test]
   fn every_call_is_noted_under_the_name_of_its_method() {
      let client = include_str!("client.rs").split("\n   fn ").skip(1);
      let asks = client.filter(|method| method.contains("ask(") || method.contains("ask::<"));
      let mut seen = 0;
      for method in asks {
         let name = method.split('(').next().unwrap();
         assert!(method.contains(&format!("\"{name}\"")), "{name}");
         seen += 1;
      }
      assert!(seen > 30, "{seen}");
   }

   #[test]
   fn conditions_are_read_for_the_host_asked_about() {
      let windows_only = "all(windows, x86_desktop)";
      assert_eq!(Host::ALL.map(|host| meets(host, windows_only)), [
         Some(false),
         Some(false),
         Some(true)
      ]);
      let not_windows =
         r#"any(target_os = "macos", not(target_arch = "x86_64"), all(unix, x86_desktop))"#;
      assert_eq!(Host::ALL.map(|host| meets(host, not_windows)), [
         Some(true),
         Some(true),
         Some(false)
      ]);
      assert_eq!(meets(Host::Linux, "feature = \"x\""), None);
      assert_eq!(meets(Host::Linux, "debug_assertions"), None);
   }

   #[test]
   fn only_windows_records_a_call() {
      let [linux, macos, windows] = Host::ALL.map(|host| host.calls().unwrap());
      assert!(windows.contains("start_recording"));
      assert!(!linux.contains("start_recording") && !macos.contains("start_recording"));
      for calls in [linux, macos, windows] {
         assert!(calls.contains("copy") && calls.contains("follow_link"));
      }
   }
}
