fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "ArduLog")
        .set("FileDescription", "ArduLog")
        .compile()
        .expect("the program icon could not be added");
}
