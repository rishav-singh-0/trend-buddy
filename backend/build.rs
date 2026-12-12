use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");
    println!(
        "cargo:rustc-env=REPLAY_TARGET={}",
        env::var("TARGET").unwrap()
    );
    if let Ok(output) = Command::new(env::var_os("RUSTC").unwrap())
        .arg("--version")
        .output()
        && output.status.success()
        && let Ok(version) = std::str::from_utf8(&output.stdout)
    {
        println!("cargo:rustc-env=REPLAY_TOOLCHAIN={}", version.trim());
    }
}
