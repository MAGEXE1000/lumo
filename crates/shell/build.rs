//! Gives the program its icon, its manifest and what Explorer says about it.
fn main() {
    println!("cargo:rerun-if-changed=res");
    println!("cargo:rerun-if-changed=res/lumo.ico");
    println!("cargo:rerun-if-changed=res/lumo.manifest");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("res/lumo.ico")
        .set_manifest_file("res/lumo.manifest")
        .set("ProductName", "Lumo")
        .set("FileDescription", "Lumo")
        .set("CompanyName", "Lumo contributors")
        .set("OriginalFilename", "lumo.exe")
        .set("InternalName", "lumo")
        .set("LegalCopyright", "Lumo contributors, GPL-3.0");
    if let Err(e) = r.compile() {
        // The program works without it, for those who build without the resource compiler.
        println!("cargo:warning=no icon: {e}");
    }
}
