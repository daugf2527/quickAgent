//! Build script for `quickagent-iced`: embeds the Windows application icon
//! and version metadata on MSVC Windows targets without extra build crates.

fn main() {
    println!("cargo:rerun-if-changed=assets/icons/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = std::path::PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"),
    );
    let ico_path = manifest_dir.join("assets/icons/icon.ico");
    if !ico_path.is_file() {
        println!(
            "cargo:warning=Windows icon not found at {}; skipping .rc embedding",
            ico_path.display()
        );
        return;
    }

    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("quickagent.rc");
    let res_path = out_dir.join("quickagent.res");
    let ico_escaped = ico_path.to_string_lossy().replace('\\', "\\\\");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_string());
    let mut nums = version
        .split('.')
        .filter_map(|s| s.parse::<u16>().ok())
        .collect::<Vec<_>>();
    while nums.len() < 4 {
        nums.push(0);
    }

    let rc_content = format!(
        r#"1 ICON "{ico_escaped}"
1 VERSIONINFO
FILEVERSION {v0},{v1},{v2},{v3}
PRODUCTVERSION {v0},{v1},{v2},{v3}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "QuickAgent"
      VALUE "FileDescription", "QuickAgent Desktop"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "quickagent-iced"
      VALUE "OriginalFilename", "quickagent-iced.exe"
      VALUE "ProductName", "QuickAgent"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        v0 = nums[0],
        v1 = nums[1],
        v2 = nums[2],
        v3 = nums[3],
    );

    if let Err(err) = std::fs::write(&rc_path, rc_content) {
        println!("cargo:warning=failed to write {}: {err}", rc_path.display());
        return;
    }

    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        let Some(rc_exe) = find_rc_exe() else {
            println!("cargo:warning=rc.exe not found; skipping Windows icon embedding");
            return;
        };
        let status = std::process::Command::new(&rc_exe)
            .args(["/nologo", "/fo"])
            .arg(&res_path)
            .arg(&rc_path)
            .status();
        match status {
            Ok(s) if s.success() => {
                println!(
                    "cargo:rustc-link-arg-bin=quickagent-iced={}",
                    res_path.display()
                );
            }
            Ok(s) => println!("cargo:warning=rc.exe exited with status {s}; icon not embedded"),
            Err(err) => println!("cargo:warning=failed to run rc.exe: {err}"),
        }
    }
}

fn find_rc_exe() -> Option<std::path::PathBuf> {
    if let Ok(status) = std::process::Command::new("rc.exe")
        .arg("/?")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        && status.code().is_some()
    {
        return Some(std::path::PathBuf::from("rc.exe"));
    }

    for kits_root in [
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
    ] {
        let kits_bin = std::path::PathBuf::from(kits_root);
        let Ok(entries) = std::fs::read_dir(&kits_bin) else {
            continue;
        };
        let mut versions: Vec<std::path::PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        for ver in versions.into_iter().rev() {
            for arch in ["x64", "arm64", "x86"] {
                let candidate = ver.join(arch).join("rc.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}
