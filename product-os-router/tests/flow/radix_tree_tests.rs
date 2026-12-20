use product_os_router::flow_impl::core::RadixTree;
use product_os_router::Method;

#[test]
fn test_insert_and_lookup_static_routes() {
    let mut tree = RadixTree::new();
    tree.insert_with_method("/api/users", Method::GET, "get_users");
    tree.insert_with_method("/api/posts", Method::GET, "get_posts");

    let (handler, params) = tree.lookup_with_method("/api/users", &Method::GET).unwrap();
    assert_eq!(handler, "get_users");
    assert!(params.is_empty());

    let (handler, _) = tree.lookup_with_method("/api/posts", &Method::GET).unwrap();
    assert_eq!(handler, "get_posts");
}

#[test]
fn test_parameterized_routes() {
    let mut tree = RadixTree::new();
    tree.insert_with_method("/api/users/{id}", Method::GET, "get_user");

    let (handler, params) = tree
        .lookup_with_method("/api/users/42", &Method::GET)
        .unwrap();
    assert_eq!(handler, "get_user");
    assert_eq!(params.len(), 1);
    assert_eq!(params[0], ("id".to_string(), "42".to_string()));
}

#[test]
fn test_multiple_params() {
    let mut tree = RadixTree::new();
    tree.insert_with_method(
        "/api/users/{user_id}/posts/{post_id}",
        Method::GET,
        "get_post",
    );

    let (handler, params) = tree
        .lookup_with_method("/api/users/5/posts/99", &Method::GET)
        .unwrap();
    assert_eq!(handler, "get_post");
    assert_eq!(params.len(), 2);
    assert_eq!(params[0], ("user_id".to_string(), "5".to_string()));
    assert_eq!(params[1], ("post_id".to_string(), "99".to_string()));
}

#[test]
fn test_wildcard_routes() {
    let mut tree = RadixTree::new();
    tree.insert_with_method("/static/{*path}", Method::GET, "static_files");

    let (handler, params) = tree
        .lookup_with_method("/static/css/style.css", &Method::GET)
        .unwrap();
    assert_eq!(handler, "static_files");
    assert_eq!(params.len(), 1);
    assert_eq!(params[0], ("path".to_string(), "css/style.css".to_string()));
}

#[test]
fn test_method_aware_routing() {
    let mut tree = RadixTree::new();
    tree.insert_with_method("/api/users", Method::GET, "list");
    tree.insert_with_method("/api/users", Method::POST, "create");
    tree.insert_with_method("/api/users", Method::DELETE, "delete_all");

    let (h, _) = tree.lookup_with_method("/api/users", &Method::GET).unwrap();
    assert_eq!(h, "list");

    let (h, _) = tree
        .lookup_with_method("/api/users", &Method::POST)
        .unwrap();
    assert_eq!(h, "create");

    let (h, _) = tree
        .lookup_with_method("/api/users", &Method::DELETE)
        .unwrap();
    assert_eq!(h, "delete_all");

    assert!(tree
        .lookup_with_method("/api/users", &Method::PUT)
        .is_none());
}

#[test]
fn test_hot_cache_hit() {
    let mut tree = RadixTree::new();
    tree.insert_with_method("/cached", Method::GET, "cached_handler");

    // First lookup populates cache
    let _ = tree.lookup_with_method("/cached", &Method::GET);
    // Second lookup should hit cache
    let (handler, params) = tree.lookup_with_method("/cached", &Method::GET).unwrap();
    assert_eq!(handler, "cached_handler");
    assert!(params.is_empty());
}

#[test]
fn test_root_path() {
    let mut tree = RadixTree::new();
    tree.insert_with_method("/", Method::GET, "root");

    // Root path after splitting on '/' and filtering empty is an empty segments list
    let result = tree.lookup_with_method("/", &Method::GET);
    assert!(result.is_some());
}

#[test]
fn test_unmatched_route_returns_none() {
    let mut tree = RadixTree::new();
    tree.insert_with_method("/api/users", Method::GET, "users");

    assert!(tree
        .lookup_with_method("/api/posts", &Method::GET)
        .is_none());
    assert!(tree
        .lookup_with_method("/nonexistent", &Method::GET)
        .is_none());
}

#[test]
fn test_many_routes_stress() {
    let mut tree = RadixTree::new();
    for i in 0..200 {
        tree.insert_with_method(&format!("/api/resource/{}", i), Method::GET, i);
    }

    for i in 0..200 {
        let result = tree.lookup_with_method(&format!("/api/resource/{}", i), &Method::GET);
        assert!(result.is_some(), "Route {} not found", i);
        let (handler, _) = result.unwrap();
        assert_eq!(handler, i);
    }
}

#[test]
fn test_clone() {
    let mut tree = RadixTree::new();
    tree.insert_with_method("/a", Method::GET, 1u32);
    tree.insert_with_method("/b", Method::POST, 2u32);

    let mut cloned = tree.clone();
    let (h, _) = cloned.lookup_with_method("/a", &Method::GET).unwrap();
    assert_eq!(h, 1);
    let (h, _) = cloned.lookup_with_method("/b", &Method::POST).unwrap();
    assert_eq!(h, 2);
}

#[test]
fn test_special_characters_in_static_segments() {
    let mut tree = RadixTree::new();
    tree.insert_with_method("/api/v1.0/users", Method::GET, "v1");
    tree.insert_with_method("/api/v2.0/users", Method::GET, "v2");

    let (h, _) = tree
        .lookup_with_method("/api/v1.0/users", &Method::GET)
        .unwrap();
    assert_eq!(h, "v1");
    let (h, _) = tree
        .lookup_with_method("/api/v2.0/users", &Method::GET)
        .unwrap();
    assert_eq!(h, "v2");
}
