fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("windows") {
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        let rc = out.join("wm-icon.rc");
        std::fs::write(&rc, "1 ICON \"assets/icon.ico\"\n").unwrap();
        let (mut command, resource) = if target.ends_with("-gnu") {
            let file = out.join("wm-icon.o");
            let mut c = std::process::Command::new("windres");
            c.arg("-i").arg(&rc).args(["-O", "coff", "-o"]).arg(&file);
            (c, file)
        } else {
            let file = out.join("wm-icon.res");
            let mut c = std::process::Command::new("rc.exe");
            c.arg("/nologo")
                .arg(format!("/fo{}", file.display()))
                .arg(rc);
            (c, file)
        };
        assert!(command
            .status()
            .expect("Windows SDK rc.exe or MinGW windres is required")
            .success());
        println!("cargo:rustc-link-arg-bin=wm-native={}", resource.display());
    }
    if std::env::var("TARGET")
        .unwrap_or_default()
        .ends_with("windows-gnu")
    {
        println!("cargo:rustc-cdylib-link-arg=-Wl,--exclude-all-symbols");
    }
    use std::{fs, path::PathBuf};
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=assets-android");
    let mut paths = vec![];
    let dirs: &[&str] = if target.contains("android") {
        // Android APK excludes bundled demo tracks/art (and SST fonts are statically embedded).
        &["ui", "devices"]
    } else {
        &["art", "demo", "ui", "fonts", "devices"]
    };
    for dir in dirs {
        let dir_path = PathBuf::from("assets").join(dir);
        if let Ok(entries) = fs::read_dir(dir_path) {
            for item in entries.flatten() {
                paths.push(format!(
                    "{dir}/{}",
                    item.file_name().to_string_lossy()
                ));
            }
        }
    }
    fs::write(
        PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("assets.rs"),
        format!("{paths:?}"),
    )
    .unwrap();
}
