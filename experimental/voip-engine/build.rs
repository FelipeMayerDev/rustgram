use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=native/bridge.cpp");
    println!("cargo:rerun-if-changed=native/bridge.h");
    for name in [
        "TGCALLS_ROOT",
        "WEBRTC_ROOT",
        "TGCALLS_LIB_DIR",
        "TG_OWT_LIB_DIR",
        "TGCALLS_LIB",
        "TG_OWT_LIB",
        "TGCALLS_EXTRA_LIBS",
        "TGCALLS_EXTRA_LIBS_FILE",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }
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
    let tg_owt_cache = PathBuf::from(&tg_owt_lib_dir).join("CMakeCache.txt");
    let tg_owt_cache_contents = std::fs::read_to_string(&tg_owt_cache).unwrap_or_else(|_| {
        panic!(
            "native-tgcalls requires a locally built TG OWT CMake tree at {} (prebuilt dummy-audio package archives are rejected)",
            tg_owt_cache.display()
        )
    });
    assert!(
        tg_owt_cache_contents
            .lines()
            .any(|line| line.trim() == "TG_OWT_BUILD_AUDIO_BACKENDS:BOOL=ON"),
        "TG OWT must be configured with TG_OWT_BUILD_AUDIO_BACKENDS=ON; dummy audio builds are rejected"
    );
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
    let mut extra = env::var("TGCALLS_EXTRA_LIBS").unwrap_or_default();
    if let Some(path) = env::var_os("TGCALLS_EXTRA_LIBS_FILE") {
        let mut path = PathBuf::from(path);
        if path.is_relative() {
            let manifest_dir = PathBuf::from(
                env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest dir missing"),
            );
            if !path.exists() {
                if let Ok(relative_to_crate) = path.strip_prefix("experimental/voip-engine") {
                    path = manifest_dir.join(relative_to_crate);
                } else {
                    path = manifest_dir.join(path);
                }
            }
        }
        let file = std::fs::read_to_string(path).expect("could not read TGCALLS_EXTRA_LIBS_FILE");
        extra.push(' ');
        extra.push_str(
            &file
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }

    let mut bridge = cc::Build::new();
    bridge
        .cpp(true)
        .std("c++20")
        .file("native/bridge.cpp")
        .include("native")
        .include(tgcalls.join("tgcalls"))
        .include(&tgcalls)
        .include(webrtc)
        .define("WEBRTC_APP_TDESKTOP", None);
    if env::var_os("CARGO_FEATURE_TEST_AUDIO").is_some() {
        assert_eq!(
            target_os, "linux",
            "synthetic audio integration feature is Linux-only"
        );
        bridge
            .define("VOIP_TEST_AUDIO", None)
            .file(tgcalls.join("tgcalls/FakeAudioDeviceModule.cpp"));
        println!(
            "cargo:rerun-if-changed={}",
            tgcalls.join("tgcalls/FakeAudioDeviceModule.cpp").display()
        );
    }
    if target_os == "windows" {
        bridge.define("WEBRTC_WIN", None);
    } else {
        bridge
            .define("WEBRTC_LINUX", None)
            .define("WEBRTC_POSIX", None);
    }
    bridge.compile("voip_engine_bridge");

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
