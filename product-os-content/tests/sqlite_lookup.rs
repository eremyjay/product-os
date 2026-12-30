#![cfg(all(
    feature = "sqlite_relational_store",
    any(
        feature = "pathway-service",
        feature = "framework_flow",
        feature = "framework_axum"
    )
))]
use http_body_util::BodyExt;
use product_os_capabilities::Feature;
use product_os_content::{
    setup_content_store, ProductOSContentAsset, ProductOSContentPlatform, ProductOSContentSite,
};
use product_os_router::{
    shared::{Body, Request, RequestBuilder, Response},
    ProductOSRouter,
};
use product_os_store::{
    DbValue, ProductOSRelationalObject, ProductOSRelationalStore, RelationalKind, RelationalStore,
    Statement,
};
use std::sync::Arc;

async fn dispatch(router: &ProductOSRouter, request: Request) -> Response {
    #[cfg(all(
        feature = "pathway-service",
        feature = "framework_flow",
        not(feature = "framework_axum")
    ))]
    {
        use product_os_router::pathway::{RequestContext, Service};
        router
            .execute(request, &RequestContext::new())
            .await
            .unwrap()
    }
    #[cfg(not(all(
        feature = "pathway-service",
        feature = "framework_flow",
        not(feature = "framework_axum")
    )))]
    {
        use product_os_router::ServiceExt;
        router
            .clone()
            .into_service()
            .oneshot(request)
            .await
            .unwrap()
    }
}
#[tokio::test]
async fn sqlite_lookup_matches_literal_and_parameter_routes_with_bound_values() {
    let mut store = ProductOSRelationalStore::try_new(&RelationalStore {
        enabled: true,
        kind: RelationalKind::Sqlite,
        db_name: ":memory:".into(),
        pool_size: 1,
        ..Default::default()
    })
    .unwrap();
    store.connect().await.unwrap();
    let store = Arc::new(store);
    setup_content_store(store.clone()).await.unwrap();
    let site = ProductOSContentSite {
        identifier: uuid::Uuid::new_v4(),
        domain: "example.test".into(),
        base_path: "/".into(),
    };
    store.insert(&site.relational_insert()).await.unwrap();
    for (path, content) in [
        ("/", "root"),
        ("/static", "static"),
        ("/users/:id", "user"),
        ("/pairs/:first/:last", "pair"),
        ("/a+b", "literal"),
        ("/invalid/:bad!", "invalid"),
        ("/slash/", "slash"),
    ] {
        let asset = ProductOSContentAsset {
            identifier: uuid::Uuid::new_v4(),
            site: site.identifier,
            reference: path.into(),
            path: path.into(),
            data: None,
            content_type: Some(format!("text/{content}")),
            ..Default::default()
        };
        store.insert(&asset.relational_insert()).await.unwrap();
        store
            .execute_statement(&Statement::new(
                "UPDATE ProductOSContentAssets SET data = ?1 WHERE reference = ?2",
                [
                    DbValue::Bytes(content.as_bytes().to_vec()),
                    DbValue::Text(path.into()),
                ],
            ))
            .await
            .unwrap();
    }
    let other_site = ProductOSContentSite {
        identifier: uuid::Uuid::new_v4(),
        domain: "other.test".into(),
        base_path: "/".into(),
    };
    store.insert(&other_site.relational_insert()).await.unwrap();
    let other_asset = ProductOSContentAsset {
        identifier: uuid::Uuid::new_v4(),
        site: other_site.identifier,
        reference: "other-static".into(),
        path: "/static".into(),
        content_type: Some("text/other".into()),
        ..Default::default()
    };
    store
        .insert(&other_asset.relational_insert())
        .await
        .unwrap();
    let content = Arc::new(ProductOSContentPlatform::new(
        store,
        None,
        None,
        "/auth".into(),
    ));
    let mut router = ProductOSRouter::new();
    content
        .register(content.clone(), "".into(), &mut router)
        .await;
    for (path, expected) in [
        ("/", Some("root")),
        ("/static", Some("static")),
        ("/users/alice", Some("user")),
        ("/users/alice/", Some("user")),
        ("/users", None),
        ("/users/alice/extra", None),
        ("/pairs/a/b", Some("pair")),
        ("/pairs/a", None),
        ("/a+b", Some("literal")),
        ("/aaab", None),
        ("/invalid/foo", None),
        ("/slash", Some("slash")),
    ] {
        let request = RequestBuilder::new()
            .uri(path)
            .header("host", "example.test")
            .body(Body::empty())
            .unwrap();
        let response = dispatch(&router, request).await;
        if let Some(expected) = expected {
            assert_eq!(response.status().as_u16(), 200, "{path}");
            assert_eq!(
                response.headers()["content-type"],
                format!("text/{expected}")
            );
            assert_eq!(
                response
                    .into_body()
                    .collect()
                    .await
                    .unwrap()
                    .to_bytes()
                    .as_ref(),
                expected.as_bytes()
            );
        } else {
            assert_eq!(response.status().as_u16(), 404, "{path}");
        }
    }
    let request = RequestBuilder::new()
        .uri("/static")
        .header("host", "other.test")
        .body(Body::empty())
        .unwrap();
    let response = dispatch(&router, request).await;
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(response.headers()["content-type"], "text/other");
    let request = RequestBuilder::new()
        .uri("/static")
        .header("host", "example.test' OR 1=1 --")
        .body(Body::empty())
        .unwrap();
    assert_eq!(dispatch(&router, request).await.status().as_u16(), 404);
}
