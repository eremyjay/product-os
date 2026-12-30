#[cfg(target_os = "linux")]
mod linux {
    //! Device-side example for USB gadget with custom interface using async IO.

    use bytes::BytesMut;
    use std::{
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
        time::Duration,
    };

    use usb_gadget::{
        default_udc,
        function::custom::{Custom, Endpoint, EndpointDirection, Event, Interface},
        Class, Config, Gadget, Id, OsDescriptor, Strings, WebUsb,
    };

    #[tokio::main]
    pub async fn run() {
        usb_gadget::remove_all().expect("cannot remove all gadgets");

        let udc_list = usb_gadget::udcs();

        match udc_list {
            Ok(list) => {
                for udc in list {
                    let name = udc.name();
                    let a_hnp_supp = udc.a_hnp_support().unwrap();
                    let b_hnp_enable = udc.b_hnp_enable().unwrap();
                    let is_otg = udc.is_otg().unwrap();
                    let is_per = udc.is_a_peripheral().unwrap();
                    let speed = udc.max_speed();

                    println!(
                        r###"
                    USB Device Controller: {:?}
                    A HNP Support {:?}
                    B HNP Enable {:?}
                    OTG {:?}
                    Peripheral {:?}
                    Speed {:?}
                "###,
                        name, a_hnp_supp, b_hnp_enable, is_otg, is_per, speed
                    )
                }
            }
            Err(e) => tracing::info!("Error getting UDCs: {:?}", e),
        }

        let (mut ep1_rx, ep1_dir) = EndpointDirection::host_to_device();
        let (mut ep2_tx, ep2_dir) = EndpointDirection::device_to_host();

        let (mut custom, handle) = Custom::builder()
            .with_interface(
                Interface::new(Class::new(0x07, 0x01, 0x02), "Product OS USB MITM")
                    .with_endpoint(Endpoint::bulk(ep1_dir))
                    .with_endpoint(Endpoint::bulk(ep2_dir)),
            )
            .build();

        let udc = default_udc().expect("cannot get UDC");
        let reg = Gadget::new(
            Class::new(0x0, 0x0, 0x0),
            Id::new(0x04b8, 0x0e28),
            Strings::new("Product OS", "MITM Printer", "000000001"),
        )
        .with_config(Config::new("product-os-usb-config").with_function(handle))
        .with_os_descriptor(OsDescriptor::microsoft())
        .with_web_usb(WebUsb::new(0xf1, "http://webusb.org"))
        .bind(&udc)
        .expect("cannot bind to UDC");

        println!(
            "Custom function at {}",
            custom.status().unwrap().path().unwrap().display()
        );
        println!();

        let ep1_control = ep1_rx.control().unwrap();
        println!("ep1 unclaimed: {:?}", ep1_control.unclaimed_fifo());
        println!("ep1 real address: {}", ep1_control.real_address().unwrap());
        println!("ep1 descriptor: {:?}", ep1_control.descriptor().unwrap());
        println!();

        let ep2_control = ep2_tx.control().unwrap();
        println!("ep2 unclaimed: {:?}", ep2_control.unclaimed_fifo());
        println!("ep2 real address: {}", ep2_control.real_address().unwrap());
        println!("ep2 descriptor: {:?}", ep2_control.descriptor().unwrap());
        println!();

        let stop = Arc::new(AtomicBool::new(false));

        let stop1 = stop.clone();
        tokio::spawn(async move {
            let size = ep1_rx.max_packet_size().unwrap();
            let mut b = 0;
            while !stop1.load(Ordering::Relaxed) {
                let data = ep1_rx
                    .recv_async(BytesMut::with_capacity(size))
                    .await
                    .expect("recv_async failed");
                match data {
                    Some(data) => {
                        println!("received {} bytes: {data:x?}", data.len());
                        if !data.iter().all(|x| *x == b) {
                            panic!("wrong data received");
                        }
                        b = b.wrapping_add(1);
                    }
                    None => {
                        println!("receive empty");
                    }
                }
            }
        });

        let stop2 = stop.clone();
        tokio::spawn(async move {
            let size = ep2_tx.max_packet_size().unwrap();
            let mut b = 0u8;
            while !stop2.load(Ordering::Relaxed) {
                let data = vec![b; size];
                match ep2_tx.send_async(data.into()).await {
                    Ok(()) => {
                        println!("sent data {b} of size {size} bytes");
                        b = b.wrapping_add(1);
                    }
                    Err(err) => panic!("send failed: {err}"),
                }
            }
        });

        let mut ctrl_data = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            custom.wait_event().await.expect("wait for event failed");
            println!("event ready");
            let event = custom.event().expect("event failed");

            println!("Event: {event:?}");
            match event {
                Event::SetupHostToDevice(req) => {
                    if req.ctrl_req().request == 255 {
                        println!("Stopping");
                        stop.store(true, Ordering::Relaxed);
                    }
                    ctrl_data = req.recv_all().unwrap();
                    println!("Control data: {ctrl_data:x?}");
                }
                Event::SetupDeviceToHost(req) => {
                    println!("Replying with data");
                    req.send(&ctrl_data).unwrap();
                }
                _ => (),
            }
        }

        tokio::time::sleep(Duration::from_secs(1)).await;

        println!("Unregistering");
        reg.remove().unwrap();
    }
}

#[cfg(target_os = "linux")]
fn main() {
    linux::run();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("USB gadget support requires Linux.");
}
