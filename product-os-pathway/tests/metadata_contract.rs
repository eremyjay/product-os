use product_os_pathway::{MetadataBuilder, MetadataError, RequestContext};

#[test]
fn limits_include_utf8_bytes_and_failed_updates_are_atomic() {
    let mut builder = MetadataBuilder::new(2, 10);
    assert_eq!(builder.insert("", "x"), Err(MetadataError::EmptyKey));
    builder.insert("é", "one").unwrap(); // Two key bytes and three value bytes.
    builder.insert("x", "1234").unwrap();
    assert_eq!(builder.insert("third", ""), Err(MetadataError::EntryLimit));
    assert_eq!(builder.insert("x", "12345"), Err(MetadataError::ByteLimit));
    builder.insert("x", "1").unwrap();
    builder.insert("é", "four").unwrap();
    let metadata = builder.build();
    assert_eq!(metadata.get("x"), Some("1"));
    assert_eq!(metadata.get("é"), Some("four"));
    assert_eq!(metadata.len(), 2);
    assert_eq!(metadata.byte_len(), 8);
}

#[test]
fn zero_limits_and_empty_values_are_respected() {
    let mut none = MetadataBuilder::new(0, 100);
    assert_eq!(none.insert("a", ""), Err(MetadataError::EntryLimit));
    let mut no_bytes = MetadataBuilder::new(1, 0);
    assert_eq!(no_bytes.insert("a", ""), Err(MetadataError::ByteLimit));
    let mut builder = MetadataBuilder::new(1, 1);
    builder.insert("a", "").unwrap();
    assert_eq!(builder.build().get("a"), Some(""));
}

#[test]
fn children_share_metadata_without_exposing_values_in_debug_output() {
    let mut builder = MetadataBuilder::new(1, 100);
    builder.insert("secret-key", "sensitive-value").unwrap();
    let builder_debug = format!("{builder:?}");
    assert!(!builder_debug.contains("secret-key"));
    assert!(!builder_debug.contains("sensitive-value"));
    let parent = RequestContext::new().with_metadata(builder.build());
    let child = parent.child(None);
    let parent_value = parent.metadata().unwrap().get("secret-key").unwrap();
    let child_value = child.metadata().unwrap().get("secret-key").unwrap();
    assert_eq!(parent_value, "sensitive-value");
    assert!(std::ptr::eq(parent_value.as_ptr(), child_value.as_ptr()));
    let context_debug = format!("{child:?}");
    assert!(!context_debug.contains("secret-key"));
    assert!(!context_debug.contains("sensitive-value"));
}
