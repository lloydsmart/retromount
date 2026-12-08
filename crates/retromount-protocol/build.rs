// Cargo supplies these for the compilation target, including cross builds.
fn main() {
    let abi = ["CARGO_CFG_TARGET_ENV", "CARGO_CFG_TARGET_ABI"]
        .map(|key| std::env::var(key).unwrap())
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    println!(
        "cargo::rustc-env=RETROMOUNT_TARGET_ABI={}",
        if abi.is_empty() { "native" } else { &abi }
    );
    println!("cargo::rerun-if-changed=build.rs");
}
