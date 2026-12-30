use product_os_flow::flow_impl::{extractors::path::deserialize_params, router::PathParams};
use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq)]
struct Five {
    a: String,
    b: String,
    c: String,
    d: String,
    e: String,
}

#[test]
fn encoded_multi_parameter_paths_decode_and_spill_correctly() {
    let params = PathParams::from(vec![
        ("a".into(), "hello%20world".into()),
        ("b".into(), "%E2%9C%93".into()),
        ("c".into(), "plain".into()),
        ("d".into(), "a%2Fb".into()),
        ("e".into(), "%252F".into()),
    ]);
    assert_eq!(
        deserialize_params::<Five>(&params).unwrap(),
        Five {
            a: "hello world".into(),
            b: "✓".into(),
            c: "plain".into(),
            d: "a/b".into(),
            e: "%2F".into(),
        }
    );
}

#[test]
fn encoded_multi_parameter_paths_reject_invalid_values() {
    for invalid in ["%FF", "%C3%28"] {
        let params = PathParams::from(vec![
            ("a".into(), invalid.into()),
            ("b".into(), "ok".into()),
        ]);
        assert!(
            deserialize_params::<std::collections::HashMap<String, String>>(&params).is_err(),
            "{invalid}"
        );
    }
}
