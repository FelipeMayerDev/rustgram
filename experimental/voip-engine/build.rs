use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=native/bridge.cpp");
    println!("cargo:rerun-if-changed=native/bridge.h");
    if env::var_os("CARGO_FEATURE_NATIVE_TGCALLS").is_none() {
        return;
    }
    let target_os = env::var("CARGO_CFG_TARGET_OS").expect("Cargo must provide target OS");
    let target_arch =
        env::var("CARGO_CFG_TARGET_ARCH").expect("Cargo must provide target architecture");
    assert!(
        (target_os == "linux" || target_os == "windows") && target_arch == "x86_64",
        "native-tgcalls currently supports Linux x86_64 and Windows x86_64"
    );
    let tgcalls = env::var_os("TGCALLS_ROOT")
        .map(PathBuf::from)
        .expect("native-tgcalls requires TGCALLS_ROOT (TelegramMessenger/tgcalls checkout)");
    let webrtc = env::var_os("WEBRTC_ROOT")
        .map(PathBuf::from)
        .expect("native-tgcalls requires WEBRTC_ROOT (tdesktop-compatible WebRTC headers)");
    let lib_dir = env::var("TGCALLS_LIB_DIR").expect(
        "native-tgcalls requires TGCALLS_LIB_DIR (tdesktop-built tgcalls/WebRTC libraries)",
    );
    let tg_owt_lib_dir = env::var("TG_OWT_LIB_DIR").unwrap_or_else(|_| lib_dir.clone());
    let tgcalls_lib = env::var("TGCALLS_LIB").expect(
        "native-tgcalls requires TGCALLS_LIB (the exact tdesktop-built tgcalls archive name)",
    );
    let tg_owt_lib = env::var("TG_OWT_LIB")
        .expect("native-tgcalls requires TG_OWT_LIB (the compatible WebRTC archive name)");
    let revision = std::process::Command::new("git")
        .args([
            "-C",
            tgcalls.to_str().expect("TGCALLS_ROOT must be UTF-8"),
            "rev-parse",
            "HEAD",
        ])
        .output()
        .expect("native-tgcalls requires git to verify the pinned source revision");
    let revision = String::from_utf8_lossy(&revision.stdout);
    assert!(
        revision.trim() == "f0bffbb7ba91a4b95136f9bd9354d3eae9226b7a",
        "TGCALLS_ROOT revision mismatch: expected tdesktop v7.4.7 tgcalls submodule f0bffbb7ba91a4b95136f9bd9354d3eae9226b7a"
    );
    let extra = env::var("TGCALLS_EXTRA_LIBS").unwrap_or_default();

    cc::Build::new()
        .cpp(true)
        .file("native/bridge.cpp")
        .include("native")
        .include(tgcalls.join("tgcalls"))
        .include(&tgcalls)
        .include(webrtc)
        .flag_if_supported("-std=c++20")
        .flag_if_supported("-fexceptions")
        .compile("voip_engine_bridge");

    println!("cargo:rustc-link-search=native={lib_dir}");
    println!("cargo:rustc-link-search=native={tg_owt_lib_dir}");
    println!("cargo:rustc-link-lib=static={tgcalls_lib}");
    println!("cargo:rustc-link-lib=static={tg_owt_lib}");
    for lib in extra.split_whitespace() {
        println!("cargo:rustc-link-lib={lib}");
    }
    if target_os == "windows" {
        for lib in [
            "ole32",
            "oleaut32",
            "uuid",
            "winmm",
            "ws2_32",
            "bcrypt",
            "crypt32",
            "secur32",
            "iphlpapi",
            "strmiids",
            "d3d11",
            "dxgi",
            "mfplat",
            "mfuuid",
            "wmcodecdspuuid",
            "propsys",
            "avrt",
        ] {
            println!("cargo:rustc-link-lib={lib}");
        }
    }
}
