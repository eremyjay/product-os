//! Observe HTTP extraction failures before a CRUD handler is entered.

use crate::{diagnostics, ProductOSServiceHandler};
use product_os_routing::backend::{
    Body, FromRequest, FromRequestParts, IntoResponse, Json, Path, Query, Request, RequestParts,
    Response,
};
use std::sync::Arc;

type State = Arc<ProductOSServiceHandler>;

fn rejection_response(
    state: &State,
    stage: &'static str,
    reason: &'static str,
    rejection: impl IntoResponse,
) -> Response<Body> {
    let response = rejection.into_response();
    let mut operation =
        diagnostics::Operation::new(&state.log_trace, "request_extract", state.store.kind());
    operation.extraction_rejected(stage, reason);
    operation.finish(response.status());
    response
}

pub(crate) struct ObservedQuery<T>(pub(crate) T);

impl<T: Send> FromRequestParts<State> for ObservedQuery<T>
where
    Query<T>: FromRequestParts<State>,
{
    type Rejection = Response<Body>;

    async fn from_request_parts(
        parts: &mut RequestParts,
        state: &State,
    ) -> Result<Self, Self::Rejection> {
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(value)) => Ok(Self(value)),
            Err(error) => Err(rejection_response(
                state,
                "query_extract",
                "query_extraction_failed",
                error,
            )),
        }
    }
}

pub(crate) struct ObservedPath(pub(crate) String);

impl FromRequestParts<State> for ObservedPath {
    type Rejection = Response<Body>;

    async fn from_request_parts(
        parts: &mut RequestParts,
        state: &State,
    ) -> Result<Self, Self::Rejection> {
        match Path::<String>::from_request_parts(parts, state).await {
            Ok(Path(value)) => Ok(Self(value)),
            Err(error) => Err(rejection_response(
                state,
                "path_extract",
                "path_extraction_failed",
                error,
            )),
        }
    }
}

pub(crate) struct ObservedJson(pub(crate) serde_json::Value);

impl FromRequest<State> for ObservedJson {
    type Rejection = Response<Body>;

    async fn from_request(request: Request<Body>, state: &State) -> Result<Self, Self::Rejection> {
        match Json::<serde_json::Value>::from_request(request, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(error) => Err(rejection_response(
                state,
                "json_extract",
                "json_extraction_failed",
                error,
            )),
        }
    }
}
