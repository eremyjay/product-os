//! Quinn transport adapter that exposes peer STOP_SENDING to request tasks.
//!
//! h3-quinn handles the control streams. Request streams additionally retain a
//! stopped future so abandoned application futures can be dropped promptly.
extern crate std as real_std;

use h3::quic::{self, ConnectionErrorIncoming, StreamErrorIncoming, StreamId, WriteBuf};
use hyper::body::{Buf, Bytes};
use real_std::{
    boxed::Box,
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{ready, Context, Poll},
};

type Stopped = Pin<Box<dyn Future<Output = ()> + Send>>;
type Bidi = (quinn::SendStream, quinn::RecvStream);
type BidiFuture = Pin<Box<dyn Future<Output = Result<Bidi, quinn::ConnectionError>> + Send>>;
type Entries = Arc<Mutex<HashMap<StreamId, Stopped>>>;

#[derive(Clone, Default)]
pub(crate) struct Cancellations(Entries);

impl Cancellations {
    pub(crate) fn take(&self, id: StreamId) -> Option<Stopped> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&id)
    }
}

pub(crate) struct Connection {
    inner: h3_quinn::Connection,
    opener: Opener,
    accepting: Option<BidiFuture>,
    cancellations: Cancellations,
}

pub(crate) struct Opener {
    inner: h3_quinn::OpenStreams,
    conn: quinn::Connection,
    opening: Option<BidiFuture>,
}

impl Connection {
    pub(crate) fn new(conn: quinn::Connection) -> (Self, Cancellations) {
        let inner = h3_quinn::Connection::new(conn.clone());
        let opener = Opener {
            inner: <h3_quinn::Connection as quic::Connection<Bytes>>::opener(&inner),
            conn,
            opening: None,
        };
        let cancellations = Cancellations::default();
        (
            Self {
                inner,
                opener,
                accepting: None,
                cancellations: cancellations.clone(),
            },
            cancellations,
        )
    }
}

fn connection_error(error: quinn::ConnectionError) -> ConnectionErrorIncoming {
    match error {
        quinn::ConnectionError::ApplicationClosed(close) => {
            ConnectionErrorIncoming::ApplicationClose {
                error_code: close.error_code.into(),
            }
        }
        quinn::ConnectionError::ConnectionClosed(close) => {
            ConnectionErrorIncoming::ConnectionClosed {
                error_code: close.error_code.into(),
            }
        }
        quinn::ConnectionError::TimedOut => ConnectionErrorIncoming::Timeout,
        error => ConnectionErrorIncoming::Undefined(Arc::new(error)),
    }
}

fn stream_id(id: quinn::StreamId) -> StreamId {
    u64::from(id).try_into().expect("valid QUIC stream ID")
}

fn read_error(error: quinn::ReadError) -> StreamErrorIncoming {
    match error {
        quinn::ReadError::Reset(code) => StreamErrorIncoming::StreamTerminated {
            error_code: code.into(),
        },
        quinn::ReadError::ConnectionLost(error) => StreamErrorIncoming::ConnectionErrorIncoming {
            connection_error: connection_error(error),
        },
        error => StreamErrorIncoming::Unknown(Box::new(error)),
    }
}

fn write_error(error: quinn::WriteError) -> StreamErrorIncoming {
    match error {
        quinn::WriteError::Stopped(code) => StreamErrorIncoming::StreamTerminated {
            error_code: code.into(),
        },
        quinn::WriteError::ConnectionLost(error) => StreamErrorIncoming::ConnectionErrorIncoming {
            connection_error: connection_error(error),
        },
        error => StreamErrorIncoming::Unknown(Box::new(error)),
    }
}

pub(crate) struct SendHalf {
    stream: quinn::SendStream,
    writing: Option<WriteBuf<Bytes>>,
    registration: Option<Cancellations>,
}

pub(crate) struct Recv(quinn::RecvStream);
pub(crate) struct Bi(SendHalf, Recv);

impl Bi {
    fn new((stream, recv): Bidi, registration: Option<Cancellations>) -> Self {
        if let Some(cancellations) = &registration {
            let stopped = stream.stopped();
            cancellations
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(
                    stream_id(stream.id()),
                    Box::pin(async move {
                        let _ = stopped.await;
                    }),
                );
        }
        Self(
            SendHalf {
                stream,
                writing: None,
                registration,
            },
            Recv(recv),
        )
    }
}

impl Drop for SendHalf {
    fn drop(&mut self) {
        if let Some(registration) = &self.registration {
            registration.take(stream_id(self.stream.id()));
        }
    }
}

impl quic::SendStream<Bytes> for SendHalf {
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), StreamErrorIncoming>> {
        if let Some(data) = &mut self.writing {
            while data.has_remaining() {
                let written = ready!(Pin::new(&mut self.stream).poll_write(cx, data.chunk()))
                    .map_err(write_error)?;
                data.advance(written);
            }
        }
        self.writing = None;
        Poll::Ready(Ok(()))
    }

    fn send_data<T: Into<WriteBuf<Bytes>>>(&mut self, data: T) -> Result<(), StreamErrorIncoming> {
        if self.writing.is_some() {
            return Err(StreamErrorIncoming::ConnectionErrorIncoming {
                connection_error: ConnectionErrorIncoming::InternalError(
                    "write already pending".into(),
                ),
            });
        }
        self.writing = Some(data.into());
        Ok(())
    }

    fn poll_finish(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), StreamErrorIncoming>> {
        ready!(quic::SendStream::poll_ready(self, cx))?;
        Poll::Ready(
            self.stream
                .finish()
                .map_err(|e| StreamErrorIncoming::Unknown(Box::new(e))),
        )
    }

    fn reset(&mut self, code: u64) {
        let _ = self
            .stream
            .reset(quinn::VarInt::from_u64(code).unwrap_or(quinn::VarInt::MAX));
    }

    fn send_id(&self) -> StreamId {
        stream_id(self.stream.id())
    }
}

impl quic::RecvStream for Recv {
    type Buf = Bytes;

    fn poll_data(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<Option<Bytes>, StreamErrorIncoming>> {
        let mut buffer = [0u8; 16 * 1024];
        let count = ready!(self.0.poll_read(cx, &mut buffer)).map_err(read_error)?;
        Poll::Ready(Ok(if count == 0 {
            None
        } else {
            Some(Bytes::copy_from_slice(&buffer[..count]))
        }))
    }

    fn stop_sending(&mut self, code: u64) {
        let _ = self
            .0
            .stop(quinn::VarInt::from_u64(code).unwrap_or(quinn::VarInt::MAX));
    }

    fn recv_id(&self) -> StreamId {
        stream_id(self.0.id())
    }
}

impl quic::SendStream<Bytes> for Bi {
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), StreamErrorIncoming>> {
        self.0.poll_ready(cx)
    }
    fn send_data<T: Into<WriteBuf<Bytes>>>(&mut self, data: T) -> Result<(), StreamErrorIncoming> {
        self.0.send_data(data)
    }
    fn poll_finish(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), StreamErrorIncoming>> {
        self.0.poll_finish(cx)
    }
    fn reset(&mut self, code: u64) {
        self.0.reset(code)
    }
    fn send_id(&self) -> StreamId {
        self.0.send_id()
    }
}

impl quic::RecvStream for Bi {
    type Buf = Bytes;
    fn poll_data(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<Option<Bytes>, StreamErrorIncoming>> {
        self.1.poll_data(cx)
    }
    fn stop_sending(&mut self, code: u64) {
        self.1.stop_sending(code)
    }
    fn recv_id(&self) -> StreamId {
        self.1.recv_id()
    }
}

impl quic::BidiStream<Bytes> for Bi {
    type SendStream = SendHalf;
    type RecvStream = Recv;
    fn split(self) -> (SendHalf, Recv) {
        (self.0, self.1)
    }
}

impl quic::OpenStreams<Bytes> for Opener {
    type BidiStream = Bi;
    type SendStream = h3_quinn::SendStream<Bytes>;

    fn poll_open_bidi(&mut self, cx: &mut Context<'_>) -> Poll<Result<Bi, StreamErrorIncoming>> {
        let future = self.opening.get_or_insert_with(|| {
            let conn = self.conn.clone();
            Box::pin(async move { conn.open_bi().await })
        });
        let result = ready!(future.as_mut().poll(cx));
        self.opening = None;
        Poll::Ready(result.map(|bidi| Bi::new(bidi, None)).map_err(|error| {
            StreamErrorIncoming::ConnectionErrorIncoming {
                connection_error: connection_error(error),
            }
        }))
    }

    fn poll_open_send(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<Self::SendStream, StreamErrorIncoming>> {
        self.inner.poll_open_send(cx)
    }

    fn close(&mut self, code: h3::error::Code, reason: &[u8]) {
        <h3_quinn::OpenStreams as quic::OpenStreams<Bytes>>::close(&mut self.inner, code, reason)
    }
}

impl quic::OpenStreams<Bytes> for Connection {
    type BidiStream = Bi;
    type SendStream = h3_quinn::SendStream<Bytes>;
    fn poll_open_bidi(&mut self, cx: &mut Context<'_>) -> Poll<Result<Bi, StreamErrorIncoming>> {
        self.opener.poll_open_bidi(cx)
    }
    fn poll_open_send(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<Self::SendStream, StreamErrorIncoming>> {
        self.opener.poll_open_send(cx)
    }
    fn close(&mut self, code: h3::error::Code, reason: &[u8]) {
        self.opener.close(code, reason)
    }
}

impl quic::Connection<Bytes> for Connection {
    type RecvStream = h3_quinn::RecvStream;
    type OpenStreams = Opener;

    fn poll_accept_recv(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<Self::RecvStream, ConnectionErrorIncoming>> {
        <h3_quinn::Connection as quic::Connection<Bytes>>::poll_accept_recv(&mut self.inner, cx)
    }

    fn poll_accept_bidi(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<Bi, ConnectionErrorIncoming>> {
        let future = self.accepting.get_or_insert_with(|| {
            let conn = self.opener.conn.clone();
            Box::pin(async move { conn.accept_bi().await })
        });
        let result = ready!(future.as_mut().poll(cx));
        self.accepting = None;
        Poll::Ready(
            result
                .map(|bidi| Bi::new(bidi, Some(self.cancellations.clone())))
                .map_err(connection_error),
        )
    }

    fn opener(&self) -> Opener {
        Opener {
            inner: self.opener.inner.clone(),
            conn: self.opener.conn.clone(),
            opening: None,
        }
    }
}
