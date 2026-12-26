use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=../mac/Resources/Info.plist");
    println!("cargo:rerun-if-changed=update-key.bin");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=icon.ico");
    for name in ["IMAGECOM_VERSION", "IMAGECOM_FEED", "IMAGECOM_UPDATE_KEY"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    // Both apps share one version, so one GitHub release updates both, and one copyright.
    let plist = fs::read_to_string("../mac/Resources/Info.plist").unwrap();
    let value = |key: &str| {
        let rest = plist.split(&format!("<key>{key}</key>")).nth(1).unwrap();
        rest.split("<string>").nth(1).unwrap().split('<').next().unwrap().to_string()
    };
    let version = env::var("IMAGECOM_VERSION").unwrap_or_else(|_| value("CFBundleShortVersionString"));
    let copyright = value("NSHumanReadableCopyright");
    println!("cargo:rustc-env=IMAGECOM_VERSION={version}");

    // The update test signs with its own key.
    let out = env::var("OUT_DIR").unwrap();
    let key = env::var("IMAGECOM_UPDATE_KEY").unwrap_or("update-key.bin".into());
    fs::write(Path::new(&out).join("copyright.txt"), &copyright).unwrap();
    fs::copy(key, Path::new(&out).join("update-key.bin")).unwrap();

    let mut n: Vec<&str> = version.split('.').collect();
    n.resize(4, "0");
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "icon.ico"
1 24 "app.manifest"
1 VERSIONINFO
FILEVERSION {0}
PRODUCTVERSION {0}
{{
  BLOCK "StringFileInfo" {{
    BLOCK "040904B0" {{
      VALUE "FileDescription", "Imagecom"
      VALUE "ProductName", "Imagecom"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "LegalCopyright", "{1}"
    }}
  }}
  BLOCK "VarFileInfo" {{ VALUE "Translation", 0x409, 1200 }}
}}
"#,
        n.join(","),
        copyright.replace('\n', ", ")
    );
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap().replace('\\', "/");
    let rc = rc.replace("\"icon.ico\"", &format!("\"{dir}/icon.ico\"")).replace("\"app.manifest\"", &format!("\"{dir}/app.manifest\""));
    let file = Path::new(&out).join("app.rc");
    fs::write(&file, rc).unwrap();
    embed_resource::compile(&file, embed_resource::NONE).manifest_required().unwrap();
}
