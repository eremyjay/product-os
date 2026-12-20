#[test]
fn public_messages_are_available() {
    assert!(!patchwork_sample::headline().is_empty());
    assert!(!patchwork_sample::closing().is_empty());
}
