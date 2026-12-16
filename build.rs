fn main() {
    println!("cargo:rerun-if-changed=bifrost.rc");
    println!("cargo:rerun-if-changed=docs/bifrost/app.ico");
    println!("cargo:rerun-if-changed=assets/bifrost.manifest");
    embed_resource::compile("bifrost.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
