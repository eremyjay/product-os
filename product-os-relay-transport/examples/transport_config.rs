//! Displays the native QUIC transport policy used by the relay.
use product_os_relay_transport::{
    direct_quic_transport_config, DIRECT_QUIC_KEEP_ALIVE_INTERVAL, DIRECT_QUIC_MAX_IDLE_TIMEOUT,
};

fn main() {
    let _transport = direct_quic_transport_config();
    println!(
        "QUIC keep-alive interval: {:?}",
        DIRECT_QUIC_KEEP_ALIVE_INTERVAL
    );
    println!(
        "QUIC maximum idle timeout: {:?}",
        DIRECT_QUIC_MAX_IDLE_TIMEOUT
    );
}
