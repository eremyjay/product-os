fn main() {
    let args = std::env::args_os().skip(1).collect();
    match product_os_vcs_client::run(args) {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("git: {error}");
            std::process::exit(2);
        }
    }
}
