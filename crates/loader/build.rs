#[path = "winres.rs"] mod winres;

fn main() {
   winres::Details::library("phoenix.dll", "Velacord runtime for Discord Phoenix").embed();
}
