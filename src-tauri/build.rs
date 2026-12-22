fn main() {
    // The frontend build fills it. It has to exist for this crate to compile, also before npm ran.
    std::fs::create_dir_all("../dist").expect("cannot create ../dist");
    tauri_build::build()
}
