use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let proto_root = manifest_dir
        .join("../../../protocol")
        .canonicalize()
        .expect("protocol directory should exist");
    let proto_file = proto_root.join("novadesk/v1/signaling.proto");

    println!("cargo:rerun-if-changed={}", proto_file.display());

    let protoc = protoc_bin_vendored::protoc_bin_path().expect("vendored protoc should exist");
    std::env::set_var("PROTOC", protoc);

    prost_build::Config::new()
        .compile_protos(&[proto_file], &[proto_root])
        .expect("failed to compile signaling.proto");
}
