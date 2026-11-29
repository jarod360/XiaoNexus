fn main() {
    match xiaonexus_supervisor::runtime::entry() {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("XiaoNexus stopped (fail-open): {error}");
            std::process::exit(1);
        }
    }
}
