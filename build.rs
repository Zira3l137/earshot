fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    {
        // Icon ID 1 is what GPUI loads for the window and taskbar.
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/icon.ico")
            .set("FileDescription", "Earshot")
            .set("ProductName", "Earshot");
        resource.compile().expect("can't embed the app icon");
    }
}
