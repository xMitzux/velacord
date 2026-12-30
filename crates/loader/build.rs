#[path = "winres.rs"] mod winres;

fn main() {
   winres::Details::library("phoenix.dll", "Velacord for Discord Phoenix").embed();
}
