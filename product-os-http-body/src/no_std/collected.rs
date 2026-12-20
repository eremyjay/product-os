use alloc::vec::Vec;
use bytes::{Buf, BufMut, Bytes, BytesMut};
use product_os_http::HeaderMap;

use super::Frame;

/// A collected body: all DATA frames concatenated, plus optional trailers.
#[derive(Debug)]
pub struct Collected<T: Buf> {
    bufs: Vec<T>,
    trailers: Option<HeaderMap>,
}

impl<T: Buf> Default for Collected<T> {
    fn default() -> Self {
        Collected {
            bufs: Vec::new(),
            trailers: None,
        }
    }
}

impl<T: Buf> Collected<T> {
    /// Push a frame into the collection.
    pub fn push_frame(&mut self, frame: Frame<T>) {
        if frame.is_data() {
            if let Ok(data) = frame.into_data() {
                self.bufs.push(data);
            }
        } else if frame.is_trailers() {
            if let Ok(trailers) = frame.into_trailers() {
                self.trailers = Some(trailers);
            }
        }
    }

    /// Returns a reference to the collected trailers, if any.
    pub fn trailers(&self) -> Option<&HeaderMap> {
        self.trailers.as_ref()
    }
}

impl Collected<Bytes> {
    /// Aggregate all collected data into a single contiguous buffer.
    pub fn aggregate(&self) -> impl Buf + '_ {
        let mut out = BytesMut::new();
        for buf in &self.bufs {
            out.put(buf.chunk());
        }
        out.freeze()
    }

    /// Convert all collected data into a single `Bytes`.
    pub fn to_bytes(&self) -> Bytes {
        let mut out = BytesMut::new();
        for buf in &self.bufs {
            out.put(buf.chunk());
        }
        out.freeze()
    }
}
