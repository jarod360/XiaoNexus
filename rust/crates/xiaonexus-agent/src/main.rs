fn main() {
    if let Err(error) = xiaonexus_agent::runtime::entry() {
        eprintln!("XiaoNexus Agent stopped: {error}");
        std::process::exit(1);
    }
}
