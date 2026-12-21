#[test]
fn public_messages_are_available() {
    assert!(!sample_project::headline().is_empty());
    assert!(!sample_project::closing().is_empty());
}
