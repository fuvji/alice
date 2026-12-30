// Give alice.exe (shipped as alice-cli.exe) the same icon resource as
// Alice.exe. Other targets build without a resource step.

fn main() {
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    alice_icon_resource::embed_icon_for_manifest(&manifest);
}
