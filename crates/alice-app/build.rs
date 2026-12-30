// Embed Alice's icon into Alice.exe so Explorer, the Start menu, Task Manager
// and the uninstaller read it from the executable itself, not only from the
// loose alice.ico file. The resource writer lives in alice-icon-resource.

fn main() {
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    alice_icon_resource::embed_icon_for_manifest(&manifest);
}
