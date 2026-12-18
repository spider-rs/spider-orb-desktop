//! Gives the Windows program its icon and version. Does nothing elsewhere.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    #[cfg(windows)]
    {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("../../assets/icon.ico")
            .set("ProductName", "Spider Orb")
            .set("FileDescription", "Spider Orb")
            .set("LegalCopyright", "MIT License");
        if let Err(error) = resource.compile() {
            println!("cargo:warning=the program has no icon: {error}");
        }
    }
}
