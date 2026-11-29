fn main() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let url = std::env::args().nth(1).unwrap_or_else(|| "https://example.com/".into());
    match ureq::get(&url).call() {
        Ok(mut r) => {
            let body = r.body_mut().read_to_string().unwrap_or_default();
            println!("{} {} bytes", r.status(), body.len());
        }
        Err(e) => println!("error: {e}"),
    }
}
