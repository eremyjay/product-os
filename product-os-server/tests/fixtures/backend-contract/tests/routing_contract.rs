use product_os_http_body::BodyExt;
use product_os_routing::{shared, ProductOSRouter};
use std::{
    collections::HashMap,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
};
use tower::ServiceExt;

fn request(method: &str, path: &str) -> shared::Request {
    shared::RequestBuilder::new()
        .method(method)
        .uri(path)
        .body(shared::Body::empty())
        .unwrap()
}

async fn body(response: shared::Response) -> String {
    String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap()
}

#[tokio::test]
async fn static_parameter_and_extension_method_precedence_match() {
    let mut router = ProductOSRouter::new();
    router.add_get("/items/new", || async { "static" });
    router.add_get("/items/:id", || async { "parameter" });
    router.add_handler(
        "/methods",
        shared::Method::ANY,
        |request: shared::Request| async move { request.method().as_str().to_owned() },
    );
    router.add_get("/methods", || async { "get" });
    let service = router.into_shared_service();

    assert_eq!(
        body(
            service
                .clone()
                .oneshot(request("GET", "/items/new"))
                .await
                .unwrap()
        )
        .await,
        "static"
    );
    assert_eq!(
        body(
            service
                .clone()
                .oneshot(request("GET", "/items/42"))
                .await
                .unwrap()
        )
        .await,
        "parameter"
    );
    assert_eq!(
        body(
            service
                .clone()
                .oneshot(request("GET", "/methods"))
                .await
                .unwrap()
        )
        .await,
        "get"
    );
    assert_eq!(
        body(service.oneshot(request("PURGE", "/methods")).await.unwrap()).await,
        "PURGE"
    );
}

#[tokio::test]
async fn static_routes_take_precedence_over_wildcards() {
    let mut router = ProductOSRouter::new();
    router.add_get("/files/new", || async { "static" });
    router.add_get("/files/*path", || async { "wildcard" });
    let service = router.into_shared_service();

    for (path, expected) in [("/files/new", "static"), ("/files/a/b", "wildcard")] {
        let response = service.clone().oneshot(request("GET", path)).await.unwrap();
        assert_eq!(body(response).await, expected, "{path}");
    }
}

#[test]
fn parameter_and_wildcard_routes_at_the_same_position_conflict() {
    let mut router = ProductOSRouter::new();
    router.add_get("/items/:id", || async { "parameter" });
    let conflict = std::panic::catch_unwind(AssertUnwindSafe(|| {
        router.add_get("/items/*rest", || async { "wildcard" });
    }));
    assert!(conflict.is_err());
}

#[tokio::test]
async fn shared_prefix_routes_keep_their_own_parameter_names() {
    let mut router = ProductOSRouter::new();
    router.add_get(
        "/accounts/:account_id/files/:file_id",
        |shared::Path(params): shared::Path<HashMap<String, String>>| async move {
            format!("{}:{}", params["account_id"], params["file_id"])
        },
    );
    router.add_get(
        "/accounts/:owner_id/metadata",
        |shared::Path(params): shared::Path<HashMap<String, String>>| async move {
            params["owner_id"].clone()
        },
    );
    let service = router.into_shared_service();

    let response = service
        .clone()
        .oneshot(request("GET", "/accounts/acct-1/files/file-2"))
        .await
        .unwrap();
    assert_eq!(body(response).await, "acct-1:file-2");
    let response = service
        .oneshot(request("GET", "/accounts/acct-2/metadata"))
        .await
        .unwrap();
    assert_eq!(body(response).await, "acct-2");
}

#[tokio::test]
async fn path_parameters_decode_once_and_reject_invalid_encodings() {
    let mut router = ProductOSRouter::new();
    router.add_get(
        "/items/:id",
        |shared::Path(id): shared::Path<String>| async move { id },
    );
    router.add_get(
        "/files/*path",
        |shared::Path(path): shared::Path<String>| async move { path },
    );
    let service = router.into_shared_service();

    for (path, expected) in [
        ("/items/a%20b", "a b"),
        ("/items/a+b", "a+b"),
        ("/items/a%2Fb", "a/b"),
        ("/items/a%252Fb", "a%2Fb"),
        ("/items/%E2%9C%93", "✓"),
        ("/files/a/b", "a/b"),
        ("/files/a%2Fb/c", "a/b/c"),
    ] {
        let response = service.clone().oneshot(request("GET", path)).await.unwrap();
        assert_eq!(response.status(), shared::StatusCode::OK, "{path}");
        assert_eq!(body(response).await, expected, "{path}");
    }

    let response = service
        .clone()
        .oneshot(request("GET", "/items/%GG"))
        .await
        .unwrap();
    assert_eq!(response.status(), shared::StatusCode::OK);
    assert_eq!(body(response).await, "%GG");

    let response = service
        .clone()
        .oneshot(request("GET", "/items/%FF"))
        .await
        .unwrap();
    assert_eq!(response.status(), shared::StatusCode::BAD_REQUEST);

    for path in ["/files", "/files/"] {
        let response = service.clone().oneshot(request("GET", path)).await.unwrap();
        assert_eq!(response.status(), shared::StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn trailing_slashes_and_empty_segments_are_distinct() {
    let mut router = ProductOSRouter::new();
    router.add_get("/exact", || async { "exact" });
    router.add_get("/exact/", || async { "trailing" });
    router.add_get("/segments//empty", || async { "empty" });
    router.add_get("/docs/雪", || async { "unicode" });
    let service = router.into_shared_service();

    for (path, expected) in [
        ("/exact", "exact"),
        ("/exact/", "trailing"),
        ("/segments//empty", "empty"),
        ("/docs/雪", "unicode"),
    ] {
        let response = service.clone().oneshot(request("GET", path)).await.unwrap();
        assert_eq!(response.status(), shared::StatusCode::OK, "{path}");
        assert_eq!(body(response).await, expected, "{path}");
    }

    for path in ["/exact//", "/segments/empty", "/segments///empty"] {
        let response = service.clone().oneshot(request("GET", path)).await.unwrap();
        assert_eq!(response.status(), shared::StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn method_router_composition_and_fallback_are_portable() {
    let mut router = ProductOSRouter::new();
    router.add_route(
        "/composed",
        shared::MethodRouter::new()
            .get(|| async { "composed-get" })
            .post(|| async { "composed-post" })
            .any(|| async { "composed-any" }),
    );
    router.set_fallback(
        shared::MethodRouter::new()
            .get(|| async { "fallback-get" })
            .any(|| async { "fallback-any" }),
    );
    let service = router.into_shared_service();

    for (method, path, expected) in [
        ("GET", "/composed", "composed-get"),
        ("POST", "/composed", "composed-post"),
        ("PURGE", "/composed", "composed-any"),
        ("GET", "/missing", "fallback-get"),
        ("PURGE", "/missing", "fallback-any"),
    ] {
        let response = service
            .clone()
            .oneshot(request(method, path))
            .await
            .unwrap();
        assert_eq!(body(response).await, expected, "{method} {path}");
    }
}

#[tokio::test]
async fn middleware_sees_the_original_uri_while_path_values_are_decoded() {
    let seen_uri = Arc::new(Mutex::new(None));
    let captured_uri = seen_uri.clone();
    let mut router = ProductOSRouter::new();
    router.add_middleware(tower::util::MapRequestLayer::new(
        move |request: shared::Request| {
            *captured_uri.lock().unwrap() = Some(request.uri().path().to_owned());
            request
        },
    ));
    router.add_get(
        "/items/:id",
        |shared::Path(id): shared::Path<String>| async move { id },
    );
    let response = router
        .into_shared_service()
        .oneshot(request("GET", "/items/a%2Fb"))
        .await
        .unwrap();

    assert_eq!(body(response).await, "a/b");
    assert_eq!(seen_uri.lock().unwrap().as_deref(), Some("/items/a%2Fb"));
}

#[test]
fn duplicate_method_registration_is_rejected() {
    let mut router = ProductOSRouter::new();
    router.add_get("/duplicate", || async { "first" });
    let duplicate = std::panic::catch_unwind(AssertUnwindSafe(|| {
        router.add_get("/duplicate", || async { "second" });
    }));
    assert!(duplicate.is_err());
}
