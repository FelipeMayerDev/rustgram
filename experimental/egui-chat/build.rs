fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=rustgram.rc");
        println!("cargo:rerun-if-changed=../../native/icons/icon.ico");
        embed_resource::compile("rustgram.rc", embed_resource::NONE)
            .manifest_required()
            .expect("failed to embed the Rustgram Windows icon");
    }
}
