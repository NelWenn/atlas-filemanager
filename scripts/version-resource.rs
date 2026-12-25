// The name and version Windows shows for a program: file properties, Task Manager, "Open with".
#[allow(clippy::disallowed_methods)] // reason: a build script has no interface to block
pub fn embed(name: &str) {
    println!("cargo:rerun-if-env-changed=ATLAS_RELEASE_VERSION");
    let version = std::env::var("ATLAS_RELEASE_VERSION")
        .or_else(|_| std::env::var("CARGO_PKG_VERSION"))
        .unwrap_or_default();
    let mut numbers = version
        .split(['.', '-', '+'])
        .map(|part| part.parse::<u16>().unwrap_or(0));
    let numbers = [(); 4].map(|()| numbers.next().unwrap_or(0).to_string());
    let numbers = numbers.join(",");
    let resource = format!(
        r#"1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
{{
  BLOCK "StringFileInfo"
  {{
    BLOCK "040904b0"
    {{
      VALUE "FileDescription", "{name}"
      VALUE "FileVersion", "{version}"
      VALUE "ProductName", "Atlas"
      VALUE "ProductVersion", "{version}"
      VALUE "LegalCopyright", "The Atlas contributors, AGPL-3.0-or-later"
    }}
  }}
  BLOCK "VarFileInfo" {{ VALUE "Translation", 0x409, 1200 }}
}}
"#
    );
    let file = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default())
        .join("version.rc");
    if let Err(err) = std::fs::write(&file, resource)
        .map_err(|err| err.to_string())
        .and_then(|()| {
            embed_resource::compile(&file, embed_resource::NONE)
                .manifest_optional()
                .map_err(|err| err.to_string())
        })
    {
        panic!("failed to embed the version: {err}");
    }
}
