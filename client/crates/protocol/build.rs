use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("crate should live three levels under repo root");
    let proto_root = repo_root.join("protocol");
    let proto_file = proto_root
        .join("novadesk")
        .join("v1")
        .join("signaling.proto");
    assert!(
        proto_file.exists(),
        "signaling.proto not found at {}",
        proto_file.display()
    );

    println!("cargo:rerun-if-changed={}", proto_file.display());

    let protoc = protoc_bin_vendored::protoc_bin_path().expect("vendored protoc should exist");
    std::env::set_var("PROTOC", protoc);

    prost_build::Config::new()
        .compile_protos(&[proto_file], &[proto_root])
        .expect("failed to compile signaling.proto");
}
