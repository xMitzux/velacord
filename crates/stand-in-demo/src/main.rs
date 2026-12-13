#[cfg(unix)]
mod demo;

#[cfg(unix)]
fn main() -> misstep::Result<()> {
   demo::main()
}

#[cfg(not(unix))]
fn main() -> misstep::Result<()> {
   misstep::bail!("stand-in-demo loads libraries with dlopen, so it only runs on unix")
}
