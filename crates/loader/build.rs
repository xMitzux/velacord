#[path = "winres.rs"] mod winres;

fn main() {
   winres::embed(
      winres::Kind::Dll,
      "phoenix.dll",
      "Velacord runtime for Discord Phoenix",
      None,
      None,
   );
}
