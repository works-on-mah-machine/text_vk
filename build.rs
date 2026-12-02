use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/text_vk.rc");
    println!("cargo:rerun-if-changed=assets/text_vk.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
    let rc_path = PathBuf::from("assets/text_vk.rc");
    if !rc_path.exists() {
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        let out_res = out_dir.join("text_vk_icon.res");
        let status = Command::new("rc.exe")
            .args(["/nologo", "/fo"])
            .arg(&out_res)
            .arg(&rc_path)
            .status();
        if let Ok(s) = status {
            if s.success() {
                println!("cargo:rustc-link-arg-bin=text_vk={}", out_res.display());
            }
        }
        return;
    }

    // GNU / LLVM-MinGW (gnullvm / gnu)
    let out_obj = out_dir.join("text_vk_icon.o");
    for tool in ["llvm-windres", "windres", "x86_64-w64-mingw32-windres"] {
        let status = Command::new(tool)
            .arg(&rc_path)
            .args(["-O", "coff", "-o"])
            .arg(&out_obj)
            .status();
        if let Ok(s) = status {
            if s.success() {
                println!("cargo:rustc-link-arg-bin=text_vk={}", out_obj.display());
                return;
            }
        }
    }
}
