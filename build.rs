#[cfg(target_os = "windows")]
fn find_windows_rc_exe() -> Option<std::path::PathBuf> {
    if let Ok(out) = std::process::Command::new("where.exe")
        .arg("rc.exe")
        .output()
    {
        if out.status.success() {
            if let Some(first) = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
            {
                let p = std::path::PathBuf::from(first);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }

    let kits_bin = std::path::Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(kits_bin) {
        let mut versions: Vec<std::path::PathBuf> = entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect();
        versions.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
        for dir in versions {
            let cand = dir.join("x64").join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=ui/assets/app-icon.ico");
    println!("cargo:rerun-if-changed=ui/assets/app-icon-256.png");
    println!("cargo:rerun-if-changed=ui/assets/bridge-v2.rc");

    slint_build::compile("ui/app.slint").expect("Failed to compile Bridge V2 Slint UI");

    #[cfg(target_os = "windows")]
    {
        let out_dir = std::path::PathBuf::from(
            std::env::var("OUT_DIR").expect("OUT_DIR not set in build.rs"),
        );
        let rc_exe = find_windows_rc_exe()
            .expect("Windows SDK rc.exe not found in PATH or Windows Kits\\10\\bin\\*\\x64");
        let res_path = out_dir.join("bridge-v2-icon.res");
        let status = std::process::Command::new(&rc_exe)
            .arg("/nologo")
            .arg("/fo")
            .arg(&res_path)
            .arg("ui/assets/bridge-v2.rc")
            .status()
            .unwrap_or_else(|e| panic!("Failed to invoke {}: {}", rc_exe.display(), e));
        assert!(
            status.success() && res_path.is_file(),
            "rc.exe failed compiling ui/assets/bridge-v2.rc -> {}",
            res_path.display()
        );
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    }
}
