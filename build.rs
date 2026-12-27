fn main() {
    println!("cargo:rerun-if-changed=res");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        embed_resource::compile("res/app.rc", embed_resource::NONE).manifest_required().unwrap();
    }
}
