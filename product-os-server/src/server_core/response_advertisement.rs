//! Alt-Svc publication shared by the coordinated HTTPS and QUIC listeners.
extern crate std as real_std;
#[allow(unused_imports)]
use self::real_std::{
    borrow::ToOwned,
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

#[cfg(feature = "tls")]
use real_std::sync::atomic::{AtomicBool, Ordering};
use real_std::sync::Arc;

#[derive(Clone)]
pub struct Advertisement {
    #[cfg(feature = "tls")]
    ready: Arc<AtomicBool>,
    #[cfg(feature = "tls")]
    value: hyper::header::HeaderValue,
    settings: crate::server_core::Http3Config,
    requests: Arc<tokio::sync::Semaphore>,
    connections: Arc<tokio::sync::Semaphore>,
}

impl Advertisement {
    pub fn limits_only(settings: crate::server_core::Http3Config) -> Self {
        Self {
            #[cfg(feature = "tls")]
            ready: Arc::new(AtomicBool::new(false)),
            #[cfg(feature = "tls")]
            value: hyper::header::HeaderValue::from_static("h3=\":443\""),
            requests: Arc::new(tokio::sync::Semaphore::new(settings.max_requests)),
            connections: Arc::new(tokio::sync::Semaphore::new(settings.max_connections)),
            settings,
        }
    }

    pub fn headers_allowed<B>(&self, request: &hyper::Request<B>) -> bool {
        let mut size = request
            .uri()
            .to_string()
            .len()
            .saturating_add(request.method().as_str().len());
        for (name, value) in request.headers() {
            size = size
                .saturating_add(name.as_str().len())
                .saturating_add(value.as_bytes().len())
                .saturating_add(4);
        }
        size <= self.settings.max_header_bytes
    }

    pub fn request_too_large<B>(&self, request: &hyper::Request<B>) -> bool {
        let Some(limit) = self.settings.max_request_body_bytes else {
            return false;
        };
        request
            .headers()
            .get(hyper::header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .is_some_and(|length| length > limit)
    }

    #[cfg(feature = "http3")]
    pub fn new(
        port: u16,
        settings: crate::server_core::Http3Config,
        requests: Arc<tokio::sync::Semaphore>,
    ) -> Self {
        let max_age = settings.alt_svc_max_age;
        let value = format!("h3=\":{port}\"; ma={max_age}")
            .parse()
            .expect("numeric Alt-Svc is a valid header");
        Self {
            ready: Arc::new(AtomicBool::new(true)),
            value,
            connections: Arc::new(tokio::sync::Semaphore::new(settings.max_connections)),
            settings,
            requests,
        }
    }

    pub fn settings(&self) -> &crate::server_core::Http3Config {
        &self.settings
    }

    pub fn request_permit(&self) -> Result<tokio::sync::OwnedSemaphorePermit, ()> {
        self.requests.clone().try_acquire_owned().map_err(|_| ())
    }

    pub fn connection_permit(&self) -> Result<tokio::sync::OwnedSemaphorePermit, ()> {
        self.connections.clone().try_acquire_owned().map_err(|_| ())
    }

    pub fn configure<E>(&self, builder: &mut hyper_util::server::conn::auto::Builder<E>) {
        use real_std::time::Duration;
        builder
            .http1()
            .timer(hyper_util::rt::TokioTimer::new())
            .header_read_timeout(Duration::from_secs(self.settings.header_timeout_secs))
            .max_buf_size(self.settings.max_header_bytes.max(8192));
        builder
            .http2()
            .timer(hyper_util::rt::TokioTimer::new())
            .keep_alive_interval(Duration::from_secs(self.settings.idle_timeout_secs))
            .keep_alive_timeout(Duration::from_secs(self.settings.handshake_timeout_secs))
            .max_concurrent_streams(self.settings.max_streams)
            .max_header_list_size(self.settings.max_header_bytes.min(u32::MAX as usize) as u32);
    }

    #[cfg(feature = "http3")]
    pub fn disable(&self) {
        self.ready.store(false, Ordering::Release);
    }

    #[cfg(feature = "tls")]
    pub fn apply<B>(&self, response: &mut hyper::Response<B>) {
        if self.ready.load(Ordering::Acquire) {
            let values = response.headers_mut();
            if !values
                .get_all(hyper::header::ALT_SVC)
                .iter()
                .any(|value| value == &self.value)
            {
                values.append(hyper::header::ALT_SVC, self.value.clone());
            }
        }
    }
}

#[cfg(all(test, feature = "http3"))]
mod tests {
    use super::*;

    #[test]
    fn advertised_port_lifetime_and_withdrawal_are_configurable() {
        for age in [300, 86_400, 604_800] {
            let mut settings = crate::server_core::Http3Config::default();
            settings.alt_svc_max_age = age;
            let advertisement =
                Advertisement::new(8443, settings, Arc::new(tokio::sync::Semaphore::new(1)));
            let mut response = hyper::Response::new(());
            response
                .headers_mut()
                .append(hyper::header::ALT_SVC, "h2=\":443\"".parse().unwrap());
            advertisement.apply(&mut response);
            advertisement.apply(&mut response);
            let values: Vec<_> = response
                .headers()
                .get_all(hyper::header::ALT_SVC)
                .iter()
                .collect();
            assert_eq!(values.len(), 2);
            assert_eq!(values[1], format!("h3=\":8443\"; ma={age}").as_str());
            advertisement.disable();
            let mut response = hyper::Response::new(());
            advertisement.apply(&mut response);
            assert!(!response.headers().contains_key(hyper::header::ALT_SVC));
        }
    }
}
