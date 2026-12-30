fn main() {
    // The replay host sits at a fixed address far away from everything a game process uses, so the snapshot's own
    // addresses are free, and the parent and the child share function addresses.
    for a in ["/DYNAMICBASE:NO", "/HIGHENTROPYVA:NO", "/FIXED", "/BASE:0x5B0000000000"] {
        println!("cargo:rustc-link-arg-bin=replay={a}");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
