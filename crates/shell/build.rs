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
    } else if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        // WinLibs MinGW-w64 links a default `default-manifest.o` via GCC's `*endfile` spec,
        // which collides with our own `RT_MANIFEST` (`res/lumo.manifest`) causing GNU `ld` to emit
        // `.rsrc merge failure: multiple non-default manifests`. Strip only that duplicate entry.
        strip_mingw_default_manifest();
    }
}

fn strip_mingw_default_manifest() {
    let Ok(out_dir) = std::env::var("OUT_DIR") else { return };
    let Ok(output) = std::process::Command::new("gcc").arg("-dumpspecs").output() else { return };
    if !output.status.success() {
        return;
    }
    let specs = String::from_utf8_lossy(&output.stdout);
    let mut lines = specs.lines();
    let mut endfile_line = None;
    while let Some(line) = lines.next() {
        if line.trim() == "*endfile:" {
            endfile_line = lines.next();
            break;
        }
    }
    let Some(endfile) = endfile_line else { return };
    let needle = "%{!shared:%:if-exists(default-manifest.o%s)}";
    if !endfile.contains(needle) {
        return;
    }
    let patched = endfile.replace(needle, "");
    let spec_path = std::path::PathBuf::from(out_dir).join("no-default-manifest.specs");
    if std::fs::write(&spec_path, format!("*endfile:\n{patched}\n")).is_ok() {
        println!("cargo:rustc-link-arg-bin=lumo=-specs={}", spec_path.display());
    }
}
