fn main() {
    println!("cargo:rerun-if-changed=assets/sfxlib.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/sfxlib.ico");
        res.compile().expect("Failed to compile Windows icon resource");
    }
}
