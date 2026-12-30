fn main() {
    println!("cargo:rerun-if-changed=../crates/shell/res");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("../crates/shell/res/smooth.ico")
        .set_manifest_file("../crates/shell/res/smooth.manifest")
        .set("ProductName", "Lumo Setup")
        .set("FileDescription", "Lumo Setup")
        .set("CompanyName", "Lumo contributors")
        .set("OriginalFilename", "Lumo-Setup.exe")
        .set("InternalName", "lumo-setup")
        .set("LegalCopyright", "Lumo contributors, GPL-3.0");
    if let Err(e) = r.compile() {
        println!("cargo:warning=no icon: {e}");
    }
}
