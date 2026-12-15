use novadesk_protocol::{
    canonical_invalid_samples, canonical_valid_samples, decode_and_validate_envelope,
    encode_envelope,
};
use serde::Serialize;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

#[derive(Serialize)]
struct FixtureManifest {
    protocol_version: u32,
    valid: Vec<String>,
    invalid: Vec<String>,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: novadesk-proto-tool <generate-fixtures|verify-fixtures|encode-sample|decode-stdin> [arg]");
        std::process::exit(2);
    }

    match args[1].as_str() {
        "generate-fixtures" => {
            let dir = args.get(2).expect("missing fixtures dir");
            generate_fixtures(Path::new(dir));
        }
        "verify-fixtures" => {
            let dir = args.get(2).expect("missing fixtures dir");
            verify_fixtures(Path::new(dir));
        }
        "encode-sample" => {
            let name = args.get(2).expect("missing sample name");
            let samples = canonical_valid_samples();
            let (_, env) = samples
                .into_iter()
                .find(|(n, _)| n == name)
                .unwrap_or_else(|| panic!("unknown sample: {name}"));
            let bytes = encode_envelope(&env);
            std::io::stdout().write_all(&bytes).unwrap();
        }
        "decode-stdin" => {
            let mut buf = Vec::new();
            std::io::stdin().read_to_end(&mut buf).unwrap();
            match decode_and_validate_envelope(&buf) {
                Ok(env) => {
                    println!(
                        "ok version={} id={} payload={}",
                        env.protocol_version,
                        env.message_id,
                        env.payload.is_some()
                    );
                }
                Err(e) => {
                    eprintln!("decode error: {e}");
                    std::process::exit(1);
                }
            }
        }
        other => {
            eprintln!("unknown subcommand: {other}");
            std::process::exit(2);
        }
    }
}

fn generate_fixtures(dir: &Path) {
    let valid_dir = dir.join("valid");
    let invalid_dir = dir.join("invalid");
    fs::create_dir_all(&valid_dir).unwrap();
    fs::create_dir_all(&invalid_dir).unwrap();

    let mut valid_names = Vec::new();
    for (name, env) in canonical_valid_samples() {
        let bytes = encode_envelope(&env);
        fs::write(valid_dir.join(format!("{name}.pb")), bytes).unwrap();
        valid_names.push(format!("valid/{name}.pb"));
    }

    let mut invalid_names = Vec::new();
    for (name, bytes) in canonical_invalid_samples() {
        fs::write(invalid_dir.join(format!("{name}.pb")), bytes).unwrap();
        invalid_names.push(format!("invalid/{name}.pb"));
    }

    let manifest = FixtureManifest {
        protocol_version: novadesk_protocol::PROTOCOL_VERSION_V1,
        valid: valid_names,
        invalid: invalid_names,
    };
    let json = serde_json::to_string_pretty(&manifest).unwrap();
    fs::write(dir.join("manifest.json"), format!("{json}\n")).unwrap();
}

fn verify_fixtures(dir: &Path) {
    let valid_dir = dir.join("valid");
    let invalid_dir = dir.join("invalid");
    let mut valid_count = 0usize;
    for entry in fs::read_dir(&valid_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) == Some("pb") {
            let bytes = fs::read(&path).unwrap();
            decode_and_validate_envelope(&bytes)
                .unwrap_or_else(|e| panic!("valid fixture {:?} failed: {e}", path));
            valid_count += 1;
        }
    }
    let mut invalid_count = 0usize;
    for entry in fs::read_dir(&invalid_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) == Some("pb") {
            let bytes = fs::read(&path).unwrap();
            if decode_and_validate_envelope(&bytes).is_ok() {
                panic!("invalid fixture {:?} unexpectedly passed", path);
            }
            invalid_count += 1;
        }
    }
    assert!(valid_count > 0 && invalid_count > 0);
    println!("verified {valid_count} valid and {invalid_count} invalid fixtures");
}
