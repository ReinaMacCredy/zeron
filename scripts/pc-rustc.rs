// The rustc of pc-cargo.ps1's engine builds: rustc itself, with four threads in its front end when it compiles a
// crate of this workspace. The flag is unstable, and RUSTC_BOOTSTRAP for the whole build would also switch the
// dependencies' build scripts to nightly features. Cargo's probes (crate "___") stay plain.
use std::{env, process};

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let name = args.iter().skip_while(|arg| *arg != "--crate-name").nth(1);
    // Cargo moves a long command line to an @file.
    let file = args.iter().any(|arg| arg.to_string_lossy().starts_with('@'));
    let mut rustc = process::Command::new(&args[0]);
    rustc.args(&args[1..]);
    if file || name.is_some_and(|name| name != "___") {
        rustc.args(["-Zunstable-options", "--jobs-frontend=4"]).env("RUSTC_BOOTSTRAP", "1");
    }
    process::exit(rustc.status().expect("rustc starts").code().unwrap_or(1));
}
