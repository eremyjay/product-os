//! Tower service wrapper for handlers with inline storage optimization

use std::convert::Infallible;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::prelude::v1::*;
use std::task::{Context, Poll};

use super::body::{Body, Response};
use crate::Request;
#[cfg(feature = "tower-compat")]
use tower::Service;

use super::Handler;

/// Inline storage for handlers - avoids heap allocation for small handlers
pub enum HandlerStorage<H> {
    Inline(H),
    Boxed(Box<H>),
}

impl<H> HandlerStorage<H> {
    pub fn new(handler: H) -> Self {
        if std::mem::size_of::<H>() <= 64 {
            Self::Inline(handler)
        } else {
            Self::Boxed(Box::new(handler))
        }
    }

    pub fn get(&self) -> &H {
        match self {
            Self::Inline(h) => h,
            Self::Boxed(h) => &**h,
        }
    }
}

/// Tower service wrapper for handlers
pub struct HandlerService<H, T, S> {
    handler: HandlerStorage<H>,
    state: S,
    _marker: PhantomData<T>,
}

impl<H, T, S> HandlerService<H, T, S>
where
    H: Handler<T, S>,
    S: Clone,
{
    pub fn new(handler: H, state: S) -> Self {
        Self {
            handler: HandlerStorage::new(handler),
            state,
            _marker: PhantomData,
        }
    }
}

impl<H, T, S> Clone for HandlerService<H, T, S>
where
    H: Clone,
    S: Clone,
{
    fn clone(&self) -> Self {
        Self {
            handler: match &self.handler {
                HandlerStorage::Inline(h) => HandlerStorage::Inline(h.clone()),
                HandlerStorage::Boxed(h) => HandlerStorage::Boxed(h.clone()),
            },
            state: self.state.clone(),
            _marker: PhantomData,
        }
    }
}

#[cfg(feature = "tower-compat")]
impl<H, T, S> Service<Request<Body>> for HandlerService<H, T, S>
where
    H: Handler<T, S>,
    S: Clone + Send + Sync + 'static,
    T: 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        let handler = match &self.handler {
            HandlerStorage::Inline(h) => h.clone(),
            HandlerStorage::Boxed(h) => (**h).clone(),
        };
        let state = self.state.clone();

        Box::pin(async move {
            let response = handler.call(req, state).await;
            Ok(response)
        })
    }
}

#[cfg(feature = "pathway")]
impl<H, T, S> product_os_pathway::Service<Request<Body>> for HandlerService<H, T, S>
where
    H: Handler<T, S>,
    S: Clone + Send + Sync + 'static,
    T: 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future<'a>
        = product_os_pathway::SendBoxFuture<'a, Result<Response, Infallible>>
    where
        Self: 'a,
        Request<Body>: 'a;

    fn execute<'a>(
        &'a self,
        request: Request<Body>,
        _: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request<Body>: 'a,
    {
        let handler = self.handler.get().clone();
        let state = self.state.clone();
        Box::pin(async move { Ok(handler.call(request, state).await) })
    }
}
