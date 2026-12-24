//! `cfg(jit)`: the compilers are in the build. They make x86-64 code; on other machines the
//! feature `jit`, which is on by default, leaves JVMCraft with its interpreter.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(jit)");
    let var = |name| std::env::var(name).unwrap_or_default();
    if std::env::var_os("CARGO_FEATURE_JIT").is_some() && var("CARGO_CFG_TARGET_ARCH") == "x86_64" {
        println!("cargo::rustc-cfg=jit");
    }
}
