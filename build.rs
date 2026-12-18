use std::env;
use std::process::Command;

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let out = std::path::PathBuf::from(env::var_os("OUT_DIR").unwrap());
        let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
            "aarch64" => "arm64",
            "x86_64" => "x86_64",
            other => panic!("unsupported macOS target {other}"),
        };
        let mut objects = Vec::new();
        for stem in ["webview", "system_proxy", "map_updater"] {
            let source = format!("src/connector/embedded/{stem}.m");
            println!("cargo:rerun-if-changed={source}");
            let object = out.join(format!("{stem}.o"));
            assert!(
                Command::new("xcrun")
                    .args([
                        "--sdk",
                        "macosx",
                        "clang",
                        "-arch",
                        arch,
                        "-fobjc-arc",
                        "-fblocks",
                        "-c",
                        &source,
                        "-o"
                    ])
                    .arg(&object)
                    .status()
                    .unwrap()
                    .success()
            );
            objects.push(object);
        }
        // ar rcs updates members in place; start fresh so renamed objects cannot
        // retain an obsolete native function with a different calling convention.
        let archive = out.join("libchart_webview.a");
        if archive.exists() {
            std::fs::remove_file(&archive).expect("replace previous native archive");
        }
        assert!(
            Command::new("ar")
                .arg("rcs")
                .arg(&archive)
                .args(objects)
                .status()
                .unwrap()
                .success()
        );
        println!("cargo:rustc-link-search=native={}", out.display());
        println!("cargo:rustc-link-lib=static=chart_webview");
        println!("cargo:rustc-link-lib=framework=WebKit");
        println!("cargo:rustc-link-lib=framework=Cocoa");
        println!("cargo:rustc-link-lib=framework=CFNetwork");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
