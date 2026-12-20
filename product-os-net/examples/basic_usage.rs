use product_os_net::SocketAddr;

fn main() {
    let addr = SocketAddr::from(([127, 0, 0, 1], 8080));
    println!("Socket address: {}", addr);
    println!("Port: {}", addr.port());
    println!("Is IPv4: {}", addr.is_ipv4());
}
