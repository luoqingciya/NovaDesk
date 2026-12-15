use std::process::Command;

fn main() {
    let protoc = protoc_bin_vendored::protoc_bin_path().expect("vendored protoc should exist");
    let status = Command::new(protoc)
        .args(std::env::args_os().skip(1))
        .status()
        .expect("failed to execute vendored protoc");
    std::process::exit(status.code().unwrap_or(1));
}
