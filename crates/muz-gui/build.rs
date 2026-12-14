use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon_path = manifest_dir
        .join("..")
        .join("..")
        .join("docs")
        .join("prep-app-icon.ico");
    println!("cargo:rerun-if-changed={}", icon_path.display());

    if !icon_path.is_file() {
        panic!("Missing Windows icon file at {}", icon_path.display());
    }

    let Some(rc_exe) = find_windows_rc_exe() else {
        panic!("Could not locate Windows SDK rc.exe to embed PREP application icon");
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_file = out_dir.join("prep.rc");
    let res_file = out_dir.join("prep.res");

    let pkg_ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "2.0.0".to_string());
    let (maj, min, pat) = parse_version_tuple(&pkg_ver);
    let ico_rc_path = icon_path
        .canonicalize()
        .unwrap_or_else(|_| icon_path.clone())
        .to_string_lossy()
        .replace("\\\\?\\", "")
        .replace('\\', "/");

    let rc_contents = format!(
        r#"1 ICON "{ico}"

1 VERSIONINFO
FILEVERSION {maj},{min},{pat},0
PRODUCTVERSION {maj},{min},{pat},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "mlabsnz2022"
      VALUE "FileDescription", "PREP - DJ Library & Set Preparation"
      VALUE "FileVersion", "{pkg_ver}.0"
      VALUE "InternalName", "prep.exe"
      VALUE "OriginalFilename", "prep.exe"
      VALUE "ProductName", "PREP"
      VALUE "ProductVersion", "{pkg_ver}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#,
        ico = ico_rc_path,
        maj = maj,
        min = min,
        pat = pat,
        pkg_ver = pkg_ver,
    );

    fs::write(&rc_file, rc_contents).expect("Failed to write prep.rc");

    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status()
        .unwrap_or_else(|e| panic!("Failed to launch {}: {e}", rc_exe.display()));

    if !status.success() {
        panic!("rc.exe failed with exit code {:?}", status.code());
    }

    println!("cargo:rustc-link-arg-bin=prep={}", res_file.display());
}

fn parse_version_tuple(ver: &str) -> (u16, u16, u16) {
    let clean = ver.split(['-', '+']).next().unwrap_or(ver);
    let mut parts = clean.split('.');
    let maj = parts.next().and_then(|p| p.parse().ok()).unwrap_or(2);
    let min = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let pat = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    (maj, min, pat)
}

fn find_windows_rc_exe() -> Option<PathBuf> {
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let kits_roots = [
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
    ];
    let arch = if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") {
        "arm64"
    } else {
        "x64"
    };

    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    for root in kits_roots {
        let root_path = Path::new(root);
        let Ok(entries) = fs::read_dir(root_path) else {
            continue;
        };
        for entry in entries.flatten() {
            let ver_name = entry.file_name().to_string_lossy().to_string();
            let rc_path = entry.path().join(arch).join("rc.exe");
            if rc_path.is_file() {
                candidates.push((ver_name, rc_path));
            }
        }
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0));
    candidates.pop().map(|(_, p)| p)
}
