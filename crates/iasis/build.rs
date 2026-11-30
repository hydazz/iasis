use std::{env, fs, path::PathBuf};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo::rerun-if-changed=src/sharing/network.m");
        cc::Build::new()
            .file("src/sharing/network.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("iasis_network");
        println!("cargo::rustc-link-lib=objc");
        println!("cargo::rustc-link-lib=framework=SystemConfiguration");
    }
    println!("cargo::rerun-if-env-changed=IASIS_OS_UF2");
    let carried = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("IasisOS.uf2");
    match env::var_os("IASIS_OS_UF2") {
        Some(image) => {
            let image = PathBuf::from(image);
            println!("cargo::rerun-if-changed={}", image.display());
            fs::copy(&image, &carried)
                .unwrap_or_else(|error| panic!("IASIS_OS_UF2 {}: {error}", image.display()));
        }
        None => fs::write(&carried, []).expect("writing an empty image"),
    }
}
