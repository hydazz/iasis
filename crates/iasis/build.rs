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
    commit();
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

/// Name the source commit in `iasis --version`. Release builds can set `IASIS_COMMIT` where
/// there's no Git checkout.
fn commit() {
    println!("cargo::rerun-if-env-changed=IASIS_COMMIT");
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .map(|text| text.trim().to_owned())
    };
    // Rebuild when HEAD moves to another commit or branch.
    for path in ["HEAD", "packed-refs"] {
        if let Some(path) = git(&["rev-parse", "--git-path", path]) {
            println!("cargo::rerun-if-changed={path}");
        }
    }
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"])
        && let Some(path) = git(&["rev-parse", "--git-path", &branch])
    {
        println!("cargo::rerun-if-changed={path}");
    }
    let commit = env::var("IASIS_COMMIT")
        .ok()
        .or_else(|| git(&["rev-parse", "--short=8", "HEAD"]))
        .unwrap_or_else(|| "unknown commit".into());
    println!("cargo::rustc-env=IASIS_COMMIT={commit}");
}
