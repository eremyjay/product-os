//! Deterministic property checks against a simple, independent route matcher.
use product_os_flow::flow_impl::core::radix_tree::RadixTree;
use product_os_flow::Method;

struct Route {
    pattern: String,
    method: Method,
    id: usize,
}

fn match_pattern(pattern: &str, path: &str) -> Option<(Vec<u8>, Vec<(String, String)>)> {
    let pattern: Vec<_> = pattern.strip_prefix('/').unwrap().split('/').collect();
    let path: Vec<_> = path.strip_prefix('/')?.split('/').collect();
    let mut rank = Vec::new();
    let mut captures = Vec::new();
    let mut i = 0;
    for segment in pattern {
        let value = *path.get(i)?;
        if let Some(name) = segment.strip_prefix("{*").and_then(|s| s.strip_suffix('}')) {
            let rest = path[i..].join("/");
            if rest.is_empty() {
                return None;
            }
            rank.push(0);
            captures.push((name.to_owned(), rest));
            i = path.len();
        } else if let Some(name) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            if value.is_empty() {
                return None;
            }
            rank.push(1);
            captures.push((name.to_owned(), value.to_owned()));
            i += 1;
        } else {
            if segment != value {
                return None;
            }
            rank.push(2);
            i += 1;
        }
    }
    (i == path.len()).then_some((rank, captures))
}

fn reference(
    routes: &[Route],
    path: &str,
    method: &Method,
) -> Option<(usize, Vec<(String, String)>)> {
    let mut best: Option<(&str, Vec<u8>, Vec<(String, String)>)> = None;
    for route in routes {
        if let Some((rank, captures)) = match_pattern(&route.pattern, path) {
            if best
                .as_ref()
                .is_none_or(|(_, previous, _)| rank > *previous)
            {
                best = Some((&route.pattern, rank, captures));
            }
        }
    }
    let (pattern, _, captures) = best?;
    let candidates = if *method == Method::HEAD {
        vec![Method::HEAD, Method::GET, Method::ANY]
    } else {
        vec![method.clone(), Method::ANY]
    };
    for candidate in candidates {
        if let Some(route) = routes
            .iter()
            .find(|r| r.pattern == pattern && r.method == candidate)
        {
            return Some((route.id, captures));
        }
    }
    None
}

#[test]
fn generated_routes_match_reference() {
    let mut routes = Vec::new();
    let mut tree = RadixTree::new();
    let route_versions = if cfg!(miri) { 1 } else { 48 };
    let path_versions = if cfg!(miri) { 2 } else { 52 };
    for n in 0..route_versions {
        for (pattern, method) in [
            (format!("/v{n}/fixed"), Method::GET),
            (format!("/v{n}/{{id}}"), Method::GET),
            (format!("/v{n}/{{id}}"), Method::POST),
            (format!("/v{n}/branch/fixed/x"), Method::GET),
            (format!("/v{n}/branch/{{id}}/y"), Method::GET),
            (format!("/v{n}/files/{{*rest}}"), Method::ANY),
            (format!("/v{n}/files/static"), Method::HEAD),
        ] {
            let id = routes.len();
            tree.insert_with_method(&pattern, method.clone(), id);
            routes.push(Route {
                pattern,
                method,
                id,
            });
        }
    }
    for n in 0..path_versions {
        for suffix in [
            "fixed",
            "other",
            "%2F",
            "雪",
            "branch/fixed/x",
            "branch/fixed/y",
            "branch/other/y",
            "branch/other/x",
            "files/static",
            "files/a/b",
            "files/%FF",
            "files/",
            "missing",
            "other/",
        ] {
            let path = format!("/v{n}/{suffix}");
            for method in [
                Method::GET,
                Method::POST,
                Method::HEAD,
                Method::DELETE,
                Method::ANY,
            ] {
                let expected = reference(&routes, &path, &method);
                let actual = tree.lookup_with_method_shared(&path, &method);
                assert_eq!(actual, expected, "{method:?} {path}");
            }
        }
    }
}

#[test]
fn cloned_trees_and_prepared_indexes_remain_independent() {
    let mut tree = RadixTree::new();
    tree.insert("/a/{id}", 1);
    tree.insert("/b/static", 2);
    #[cfg(feature = "compiled-routes")]
    tree.prepare();
    let mut clone = tree.clone();
    clone.insert("/a/other", 3);
    clone.insert("/b/second", 4);
    #[cfg(feature = "compiled-routes")]
    clone.prepare();
    assert_eq!(
        tree.lookup_with_method_shared("/a/other", &Method::GET)
            .unwrap()
            .0,
        1
    );
    assert_eq!(
        clone
            .lookup_with_method_shared("/a/other", &Method::GET)
            .unwrap()
            .0,
        3
    );
    assert!(tree
        .lookup_with_method_shared("/b/second", &Method::GET)
        .is_none());
    assert_eq!(
        clone
            .lookup_with_method_shared("/b/second", &Method::GET)
            .unwrap()
            .0,
        4
    );
}

#[cfg(feature = "tower-compat")]
#[test]
fn encoded_captures_match_generated_utf8_and_reject_invalid_bytes() {
    futures::executor::block_on(async {
        use product_os_flow::{Body, Path, Request, Router, StatusCode};
        use product_os_http_body::BodyExt;
        use tower::ServiceExt;

        let mut router = Router::new();
        router.add_get("/value/{id}", |Path(id): Path<String>| async move { id });
        #[cfg(feature = "compiled-routes")]
        router.prepare_routes();

        let symbols = ["a", "雪", "é", "/", "%", " ", "🦀", "0", "?"];
        let mut seed = 0x1234_5678_u32;
        let max_length = if cfg!(miri) { 3 } else { 12 };
        let samples_per_length = if cfg!(miri) { 4 } else { 30 };
        for length in 1..=max_length {
            for _ in 0..samples_per_length {
                let mut value = String::new();
                for _ in 0..length {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    value.push_str(symbols[(seed as usize) % symbols.len()]);
                }
                let encoded: String = value
                    .as_bytes()
                    .iter()
                    .map(|b| format!("%{b:02X}"))
                    .collect();
                let request = Request::builder()
                    .uri(format!("/value/{encoded}"))
                    .body(Body::empty())
                    .unwrap();
                let response = router.clone().oneshot(request).await.unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                let body = response.into_body().collect().await.unwrap().to_bytes();
                assert_eq!(body.as_ref(), value.as_bytes());
            }
        }
        for encoded in ["%FF", "%C0%AF", "%ED%A0%80", "%E2%82"] {
            let request = Request::builder()
                .uri(format!("/value/{encoded}"))
                .body(Body::empty())
                .unwrap();
            assert_eq!(
                router.clone().oneshot(request).await.unwrap().status(),
                StatusCode::BAD_REQUEST
            );
        }
    });
}

#[cfg(feature = "tower-compat")]
#[test]
fn capture_extension_retains_raw_values_and_names() {
    futures::executor::block_on(async {
        use product_os_flow::flow_impl::router::PathParams;
        use product_os_flow::{Body, Extension, Request, Router};
        use product_os_http_body::BodyExt;
        use tower::ServiceExt;

        let mut router = Router::new();
        router.add_get(
            "/{name}/files/{*rest}",
            |Extension(params): Extension<PathParams>| async move {
                assert_eq!(params.len(), 2);
                assert_eq!(params.get(0), Some(("name", "a%2Fb")));
                assert_eq!(params.get(1), Some(("rest", "x/y")));
                assert_eq!(params.clone().to_vec().len(), 2);
                params
                    .iter()
                    .map(|(key, value)| format!("{key}={value}"))
                    .collect::<Vec<_>>()
                    .join("&")
            },
        );
        let request = Request::builder()
            .uri("/a%2Fb/files/x/y?query=ignored")
            .body(Body::empty())
            .unwrap();
        let response = router.oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(bytes.as_ref(), b"name=a%2Fb&rest=x/y");
    });
}

#[test]
fn wide_branches_share_updates_without_changing_snapshots() {
    let mut tree = RadixTree::new();
    let branch_count = if cfg!(miri) { 128 } else { 2_500 };
    for id in 0..branch_count {
        tree.insert(&format!("/wide/{id}"), id);
    }
    #[cfg(feature = "compiled-routes")]
    tree.prepare();
    let mut updated = tree.clone();
    updated.insert("/wide/new", 9_999);
    let sample_ids: &[usize] = if cfg!(miri) {
        &[0, 1, 127]
    } else {
        &[0, 1, 1_023, 1_024, 2_499]
    };
    for &id in sample_ids {
        let path = format!("/wide/{id}");
        assert_eq!(
            tree.lookup_with_method_shared(&path, &Method::GET)
                .unwrap()
                .0,
            id
        );
        assert_eq!(
            updated
                .lookup_with_method_shared(&path, &Method::GET)
                .unwrap()
                .0,
            id
        );
    }
    assert!(tree
        .lookup_with_method_shared("/wide/new", &Method::GET)
        .is_none());
    assert_eq!(
        updated
            .lookup_with_method_shared("/wide/new", &Method::GET)
            .unwrap()
            .0,
        9_999
    );
}

#[test]
fn method_listing_preserves_registration_order() {
    let mut tree = RadixTree::new();
    tree.insert_with_method("/items", Method::POST, 1);
    tree.insert_with_method("/items", Method::GET, 2);
    tree.insert_with_method("/items", Method::DELETE, 3);
    assert_eq!(
        tree.methods_for_path("/items").unwrap(),
        vec![Method::POST, Method::GET, Method::DELETE, Method::HEAD]
    );
}

#[test]
fn layered_updates_preserve_every_snapshot() {
    let mut initial = RadixTree::new();
    for id in 0..40 {
        initial.insert(&format!("/wide/{id}/base"), id);
    }
    let mut snapshots = vec![initial];
    for generation in 0..12 {
        let mut next = snapshots.last().unwrap().clone();
        next.insert(&format!("/wide/0/update{generation}"), 100 + generation);
        #[cfg(feature = "compiled-routes")]
        next.prepare();
        snapshots.push(next);
    }
    for (generation, tree) in snapshots.iter().enumerate() {
        for update in 0..12 {
            let found =
                tree.lookup_with_method_shared(&format!("/wide/0/update{update}"), &Method::GET);
            assert_eq!(
                found.map(|(id, _)| id),
                (update < generation).then_some(100 + update)
            );
        }
    }
}

#[test]
fn seeded_route_fuzz_matches_reference() {
    let specs = [
        ("/a/fixed/end", Method::GET),
        ("/a/{id}/end", Method::POST),
        ("/a/{id}/other", Method::GET),
        ("/files/{*rest}", Method::ANY),
        ("/files/static", Method::HEAD),
    ];
    let mut tree = RadixTree::new();
    let routes: Vec<_> = specs
        .into_iter()
        .enumerate()
        .map(|(id, (pattern, method))| {
            tree.insert_with_method(pattern, method.clone(), id);
            Route {
                pattern: pattern.to_owned(),
                method,
                id,
            }
        })
        .collect();
    let pieces = [
        "a", "files", "fixed", "end", "other", "", "%2F", "%FF", "雪", "static",
    ];
    let methods = [Method::GET, Method::POST, Method::HEAD, Method::DELETE];
    let mut seed = 0x729a_51d3_u32;
    let samples = if cfg!(miri) { 100 } else { 10_000 };
    for _ in 0..samples {
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as usize
        };
        let count = 1 + next() % 5;
        let mut path = String::new();
        for _ in 0..count {
            path.push('/');
            path.push_str(pieces[next() % pieces.len()]);
        }
        let method = &methods[next() % methods.len()];
        assert_eq!(
            tree.lookup_with_method_shared(&path, method),
            reference(&routes, &path, method),
            "{method:?} {path}"
        );
    }
}
