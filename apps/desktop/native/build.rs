fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");

    #[cfg(windows)]
    {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("icons/icon.ico");
        resource.set("ProductName", "Drift");
        resource.set("FileDescription", "Drift");
        resource.set("LegalCopyright", "GPL-3.0");
        resource
            .compile()
            .expect("could not embed Windows resources");
    }
}
