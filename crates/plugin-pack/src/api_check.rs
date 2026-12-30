use std::path::Path;

use misstep::Report;
use wit_parser::{
   Function,
   FunctionKind,
   Handle,
   Interface,
   PackageId,
   Resolve,
   Type,
   TypeDefKind,
   TypeId,
   WorldItem,
   WorldKey,
};

struct Wit {
   all:     Resolve,
   package: PackageId,
}

pub fn run(released: &Path, current: &Path) -> misstep::Result<()> {
   let broken = breaks(&Wit::read(released)?, &Wit::read(current)?);
   if broken.is_empty() {
      return Ok(());
   }
   let list = broken.join("\n  ");
   Err(Report::msg(format!(
      "plugins built for {} would no longer load:\n  {list}",
      released.display()
   )))
}

fn breaks(old: &Wit, new: &Wit) -> Vec<String> {
   let mut broken = Vec::new();
   let (was, now) = (
      &old.all.packages[old.package],
      &new.all.packages[new.package],
   );
   if was.name != now.name {
      broken.push(format!(
         "the package {} was renamed to {}",
         was.name, now.name
      ));
   }
   for (name, world) in &was.worlds {
      let Some(kept) = now.worlds.get(name) else {
         broken.push(format!("there's no world {name} any more"));
         continue;
      };
      let offered: Vec<String> = new.all.worlds[*kept]
         .imports
         .keys()
         .map(|key| new.all.name_world_key(key))
         .collect();
      let wanted = old.all.worlds[*world]
         .imports
         .keys()
         .map(|key| old.all.name_world_key(key));
      broken.extend(
         wanted
            .filter(|import| !offered.contains(import))
            .map(|import| format!("the world {name} doesn't import {import} any more")),
      );
   }
   for (name, id) in &was.interfaces {
      let Some(kept) = now.interfaces.get(name) else {
         broken.push(format!("there's no interface {name} any more"));
         continue;
      };
      let before = old.shapes(&old.all.interfaces[*id]);
      let after = new.shapes(&new.all.interfaces[*kept]);
      for (item, shape) in &before {
         match after.iter().find(|(other, _)| other == item) {
            None => broken.push(format!("{name}.{item} no longer exists")),
            Some((_, now)) if now != shape => broken.push(format!("{name}.{item} changed")),
            Some(_) => {},
         }
      }
      if new.exports(name) {
         let known = &old.all.interfaces[*id].functions;
         let added = new.all.interfaces[*kept]
            .functions
            .keys()
            .filter(|item| !known.contains_key(*item));
         broken.extend(
            added.map(|item| format!("{name}.{item} is new, but plugins have to export {name}")),
         );
      }
   }
   broken
}

impl Wit {
   fn read(folder: &Path) -> misstep::Result<Self> {
      let mut all = Resolve::default();
      match all.push_dir(folder) {
         Ok((package, _)) => Ok(Self { all, package }),
         Err(err) => Err(Report::msg(format!("{}: {err:#}", folder.display()))),
      }
   }

   fn exports(&self, interface: &str) -> bool {
      self.all.packages[self.package]
         .worlds
         .values()
         .any(|world| {
            self.all.worlds[*world].exports.iter().any(|(key, item)| {
               matches!((key, item), (WorldKey::Interface(id), WorldItem::Interface { .. })
               if self.all.interfaces[*id].name.as_deref() == Some(interface))
            })
         })
   }

   fn shapes<'a>(&self, interface: &'a Interface) -> Vec<(&'a str, String)> {
      let types = interface
         .types
         .iter()
         .map(|(name, id)| (name.as_str(), self.named(*id)));
      let functions = interface
         .functions
         .iter()
         .map(|(name, function)| (name.as_str(), self.function(function)));
      types.chain(functions).collect()
   }

   fn function(&self, function: &Function) -> String {
      let kind = match function.kind {
         FunctionKind::Freestanding => "func",
         FunctionKind::AsyncFreestanding => "async func",
         FunctionKind::Getter => "get",
         FunctionKind::Setter => "set",
         FunctionKind::Method(_) => "method",
         FunctionKind::AsyncMethod(_) => "async method",
         FunctionKind::MethodGetter(_) => "method get",
         FunctionKind::MethodSetter(_) => "method set",
         FunctionKind::Static(_) => "static",
         FunctionKind::AsyncStatic(_) => "async static",
         FunctionKind::StaticGetter(_) => "static get",
         FunctionKind::StaticSetter(_) => "static set",
         FunctionKind::Constructor(_) => "constructor",
      };
      let params = list(&function.params, |param| {
         format!("{}: {}", param.name, self.shape(param.ty))
      });
      format!("{kind}({params}) -> {}", self.maybe(function.result))
   }

   fn maybe(&self, ty: Option<Type>) -> String {
      ty.map_or_else(|| "_".to_owned(), |ty| self.shape(ty))
   }

   fn shape(&self, ty: Type) -> String {
      match ty {
         Type::Id(id) => self.named(id),
         plain => format!("{plain:?}"),
      }
   }

   fn named(&self, id: TypeId) -> String {
      let ty = &self.all.types[id];
      let shape = self.kind(&ty.kind);
      match &ty.name {
         Some(name) => format!("{name} = {shape}"),
         None => shape,
      }
   }

   fn kind(&self, kind: &TypeDefKind) -> String {
      let inside = match kind {
         TypeDefKind::Resource | TypeDefKind::Unknown => String::new(),
         TypeDefKind::Record(record) => {
            list(&record.fields, |field| {
               format!("{}: {}", field.name, self.shape(field.ty))
            })
         },
         TypeDefKind::Variant(variant) => {
            list(&variant.cases, |case| {
               format!("{}({})", case.name, self.maybe(case.ty))
            })
         },
         TypeDefKind::Enum(choices) => list(&choices.cases, |case| case.name.clone()),
         TypeDefKind::Flags(flags) => list(&flags.flags, |flag| flag.name.clone()),
         TypeDefKind::Tuple(tuple) => list(&tuple.types, |ty| self.shape(*ty)),
         TypeDefKind::Handle(Handle::Own(id) | Handle::Borrow(id)) => self.named(*id),
         TypeDefKind::Result(result) => {
            format!("{}, {}", self.maybe(result.ok), self.maybe(result.err))
         },
         TypeDefKind::Map(key, value) => format!("{}, {}", self.shape(*key), self.shape(*value)),
         TypeDefKind::FixedLengthList(ty, len) => format!("{}, {len}", self.shape(*ty)),
         TypeDefKind::Future(ty) | TypeDefKind::Stream(ty) => self.maybe(*ty),
         TypeDefKind::Option(ty) | TypeDefKind::List(ty) | TypeDefKind::Type(ty) => self.shape(*ty),
      };
      format!("{}<{inside}>", kind.as_str())
   }
}

fn list<T>(items: &[T], text: impl Fn(&T) -> String) -> String {
   items.iter().map(text).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
   use super::*;

   const RELEASED: &str = "\
package velacord:test;
interface people {
   record person { id: u64, name: string }
   find: func(id: u64) -> option<person>;
}
interface plugin { start: func(); }
world mod { import people; export plugin; }";

   fn wit(text: &str) -> Wit {
      let mut all = Resolve::default();
      let package = all
         .push_str("test.wit", text)
         .expect("the text is valid wit");
      Wit { all, package }
   }

   fn broken(from: &str, to: &str) -> Vec<String> {
      assert!(RELEASED.contains(from));
      breaks(&wit(RELEASED), &wit(&RELEASED.replace(from, to)))
   }

   #[test]
   fn additions_keep_old_plugins_working() {
      assert!(breaks(&wit(RELEASED), &wit(RELEASED)).is_empty());
      assert!(
         broken(
            "interface people {",
            "interface people { count: func() -> u32;"
         )
         .is_empty()
      );
   }

   #[test]
   fn a_changed_record_breaks_everything_that_uses_it() {
      let changed = ["people.person changed", "people.find changed"];
      assert_eq!(
         broken("name: string", "name: string, nick: string"),
         changed
      );
      assert_eq!(
         broken("id: u64, name: string", "name: string, id: u64"),
         changed
      );
      assert_eq!(broken("find: func(id: u64)", "find: func(who: u64)"), [
         "people.find changed"
      ]);
   }

   #[test]
   fn an_exported_interface_cannot_grow() {
      let grown = broken("start: func();", "start: func(); stop: func();");
      assert_eq!(grown, [
         "plugin.stop is new, but plugins have to export plugin"
      ]);
   }

   #[test]
   fn a_missing_interface_is_named() {
      let gone = broken("import people; ", "");
      assert_eq!(gone, [
         "the world mod doesn't import velacord:test/people any more"
      ]);
   }
}
