//! Gives the installer its icon, its name and its manifest (no administrator rights).
#[path = "../../scripts/version-resource.rs"]
mod version;

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/windows/setup.rc");
    println!("cargo:rerun-if-changed=../../packaging/windows/setup.ico");
    println!("cargo:rerun-if-changed=../../packaging/windows/setup.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if let Err(err) =
            embed_resource::compile("../../packaging/windows/setup.rc", embed_resource::NONE)
                .manifest_required()
        {
            panic!("failed to embed the installer's resources: {err}");
        }
        version::embed("Atlas Setup");
    }
}
