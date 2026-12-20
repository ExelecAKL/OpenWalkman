fn main() {
    println!("cargo:rerun-if-changed=../installer/windows/media/wm.ico");
    println!("cargo:rerun-if-changed=../dist/Walkman-Windows-x64.msi");
    println!("cargo:rerun-if-changed=../dist/Walkman-Linux-x64.tar.gz");
    #[cfg(target_os = "windows")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let ico = std::path::Path::new("../installer/windows/media/wm.ico");
        if ico.exists() {
            let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
            let rc = out.join("setup.rc");
            let obj = out.join("setup.res.o");
            let abs = std::fs::canonicalize(ico).unwrap_or_else(|_| ico.to_path_buf());
            let escaped = abs.to_string_lossy().replace("\\\\?\\", "").replace('\\', "/");
            let _ = std::fs::write(&rc, format!("1 ICON \"{escaped}\"\n"));
            if std::process::Command::new("windres")
                .args([rc.to_str().unwrap(), "-O", "coff", "-o", obj.to_str().unwrap()])
                .status()
                .is_ok_and(|s| s.success())
            {
                println!("cargo:rustc-link-arg={}", obj.display());
            }
        }
    }
}
