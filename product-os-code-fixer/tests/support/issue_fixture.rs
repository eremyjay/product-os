use std::fs;

pub fn create() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"issue-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
    fs::write(dir.path().join("src/lib.rs"), include_str!("../fixtures/issue_source.txt")).unwrap();
    dir
}
