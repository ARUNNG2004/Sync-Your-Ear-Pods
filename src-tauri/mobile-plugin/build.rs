fn main() {
    // No commands: the app calls this plugin from Rust only, never from the web page.
    tauri_plugin::Builder::new(&[]).android_path("android").build();
}
