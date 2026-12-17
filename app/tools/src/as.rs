//! Stand-in for GNU `as`, used only by GNU dlltool while building this project.
//! Forwards the assembly job to LLVM's clang from the Android NDK.
use std::process::{exit, Command};

const CLANG: &str = "D:/dev/android-sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/windows-x86_64/bin/clang.exe";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = None;
    let mut inputs = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "-o" {
            out = args.get(i + 1).cloned();
            i += 2;
            continue;
        }
        if !a.starts_with('-') {
            inputs.push(a.clone());
        }
        i += 1;
    }
    let Some(out) = out else {
        eprintln!("as shim: no -o given");
        exit(1);
    };
    let clang = std::env::var("REQSCOPE_CLANG").unwrap_or_else(|_| CLANG.to_string());
    let status = Command::new(clang)
        .args(["--target=x86_64-w64-windows-gnu", "-c", "-x", "assembler", "-o", &out])
        .args(&inputs)
        .status();
    match status {
        Ok(s) => exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("as shim: couldn't run clang: {e}");
            exit(1);
        }
    }
}
