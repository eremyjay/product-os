use crate::protocols::Status;

pub mod nordvpn;

use product_os_utilities::ProductOSError;


pub trait Provider: Send + Sync {
    fn refresh_config(&mut self, download: bool, extract: bool) -> impl std::future::Future<Output = Result<(), ProductOSError>> + Send;
    fn connect(&mut self) -> impl std::future::Future<Output = Status> + Send;
    fn disconnect(&mut self) -> impl std::future::Future<Output = Status> + Send;
    fn get_status(&self) -> Status;

    fn get_host(&self) -> String;
    fn get_port(&self) -> u16;
}
