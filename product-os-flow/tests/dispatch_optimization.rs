use product_os_flow::flow_impl::extractors::path::deserialize_params;
use product_os_flow::flow_impl::router::PathParams;
#[cfg(feature = "tower-compat")]
use product_os_flow::{Body, Request, Router, StatusCode};
use serde::{de::DeserializeOwned, Deserialize};
#[cfg(feature = "tower-compat")]
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
#[cfg(feature = "tower-compat")]
use tower::ServiceExt;

fn compare_scalar<T: DeserializeOwned + std::fmt::Debug + PartialEq>() {
    for raw in [
        "0",
        "-0",
        "1",
        "-1",
        "42",
        "01",
        "+1",
        "-01",
        "1.0",
        "1e2",
        "18446744073709551615",
        "18446744073709551616",
        "not-a-number",
    ] {
        let params = PathParams::from(vec![("id".into(), raw.into())]);
        assert_eq!(
            deserialize_params::<T>(&params).ok(),
            serde_json::from_str::<T>(raw).ok(),
            "{raw}"
        );
    }
}

#[test]
fn scalar_integers_match_json_behavior() {
    compare_scalar::<u8>();
    compare_scalar::<u64>();
    compare_scalar::<u128>();
    compare_scalar::<i8>();
    compare_scalar::<i64>();
    compare_scalar::<i128>();
}

#[test]
fn structured_and_encoded_parameters_remain_supported() {
    #[derive(Debug, Deserialize, PartialEq)]
    struct Params {
        name: String,
        id: u64,
    }
    let plain = PathParams::from(vec![
        ("name".into(), "plain".into()),
        ("id".into(), "42".into()),
    ]);
    assert_eq!(
        deserialize_params::<Params>(&plain).unwrap(),
        Params {
            name: "plain".into(),
            id: 42
        }
    );
    let params = PathParams::from(vec![
        ("name".into(), "a%2Fb".into()),
        ("id".into(), "42".into()),
    ]);
    assert_eq!(
        deserialize_params::<Params>(&params).unwrap(),
        Params {
            name: "a/b".into(),
            id: 42
        }
    );
    let params = PathParams::from(vec![("name".into(), "a%252Fb".into())]);
    assert_eq!(deserialize_params::<String>(&params).unwrap(), "a%2Fb");
    let invalid = PathParams::from(vec![("name".into(), "%FF".into())]);
    assert!(deserialize_params::<String>(&invalid).is_err());
}

#[cfg(feature = "tower-compat")]
struct State(Arc<AtomicUsize>);
#[cfg(feature = "tower-compat")]
impl Clone for State {
    fn clone(&self) -> Self {
        self.0.fetch_add(1, Ordering::Relaxed);
        Self(self.0.clone())
    }
}

#[cfg(feature = "tower-compat")]
#[test]
fn rejected_routes_do_not_clone_state() {
    futures::executor::block_on(async {
        let clones = Arc::new(AtomicUsize::new(0));
        let mut router = Router::new_with_state(State(clones.clone()));
        router.add_get("/items", || async { "items" });
        for (method, path, status) in [
            ("GET", "/missing", StatusCode::NOT_FOUND),
            ("POST", "/items", StatusCode::METHOD_NOT_ALLOWED),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .body(Body::empty())
                .unwrap();
            assert_eq!(
                (&mut router).oneshot(request).await.unwrap().status(),
                status
            );
        }
        assert_eq!(clones.load(Ordering::Relaxed), 0);
        let request = Request::builder()
            .uri("/items")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            (&mut router).oneshot(request).await.unwrap().status(),
            StatusCode::OK
        );
        assert_eq!(clones.load(Ordering::Relaxed), 1);
    });
}

#[cfg(feature = "tower-compat")]
#[test]
fn cloned_routers_keep_independent_configuration() {
    futures::executor::block_on(async {
        let mut original = Router::new();
        original.add_get("/original", || async { "original" });
        let mut clone = original.clone();
        clone.add_get("/clone", || async { "clone" });
        clone.add_default_header("x-clone", "yes");

        for (router, path, status, has_header) in [
            (original.clone(), "/original", StatusCode::OK, false),
            (original, "/clone", StatusCode::NOT_FOUND, false),
            (clone.clone(), "/original", StatusCode::OK, true),
            (clone, "/clone", StatusCode::OK, true),
        ] {
            let req = Request::builder().uri(path).body(Body::empty()).unwrap();
            let response = router.oneshot(req).await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers().contains_key("x-clone"), has_header);
        }
    });
}

#[cfg(feature = "tower-compat")]
#[test]
fn response_headers_and_head_remain_correct() {
    futures::executor::block_on(async {
        use product_os_http_body::BodyExt;
        let mut router = Router::new();
        router.add_get(
            "/items/{id}",
            |product_os_flow::Path(id): product_os_flow::Path<u64>| async move { id.to_string() },
        );
        router.add_default_header("x-default", "yes");

        for method in ["GET", "HEAD"] {
            let req = Request::builder()
                .method(method)
                .uri("/items/42")
                .body(Body::empty())
                .unwrap();
            let response = router.clone().oneshot(req).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response.headers()["content-type"],
                "text/plain; charset=utf-8"
            );
            assert_eq!(response.headers()["x-default"], "yes");
            if method == "HEAD" {
                assert_eq!(response.headers()["content-length"], "2");
            }
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(
                bytes.as_ref(),
                if method == "HEAD" {
                    b"".as_slice()
                } else {
                    b"42".as_slice()
                }
            );
        }
    });
}
