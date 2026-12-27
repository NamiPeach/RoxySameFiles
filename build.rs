//! Вкладає в .exe значок, опис і маніфест.
fn main() {
    for f in ["app.rc", "app.manifest", "icon.ico"] {
        println!("cargo:rerun-if-changed={f}");
    }
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("app.o");
    let tool = if cfg!(windows) { "windres" } else { "x86_64-w64-mingw32-windres" };
    let ok = std::process::Command::new(tool).args(["app.rc", "-O", "coff", "-o"]).arg(&out).status().is_ok_and(|s| s.success());
    assert!(ok, "windres не зміг зібрати app.rc");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
