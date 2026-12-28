//! Gives scamper.exe its icon and details in Windows.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icons/scamper.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icons/scamper.ico")
        .set("ProductName", "Scamper")
        .set("FileDescription", "Scamper")
        .compile()
        .expect("add the icon to scamper.exe");
}
