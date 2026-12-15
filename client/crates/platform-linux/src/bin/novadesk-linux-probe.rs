use novadesk_platform_linux::probe::LinuxHostProbe;

fn main() {
    let report = LinuxHostProbe::from_system();
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
