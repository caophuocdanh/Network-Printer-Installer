use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest = PathBuf::from("app.manifest")
            .canonicalize()
            .expect("app.manifest must exist");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());

        let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR must be set"));
        let res_path = out_dir.join("app.res");
        let status = Command::new("rc.exe")
            .args(["/nologo", "/fo"])
            .arg(&res_path)
            .arg("app.rc")
            .status()
            .expect("Failed to run rc.exe (ensure Visual Studio Build Tools / vcvars64 is active)");
        if !status.success() {
            panic!("rc.exe failed with status {status}");
        }
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    }
}
