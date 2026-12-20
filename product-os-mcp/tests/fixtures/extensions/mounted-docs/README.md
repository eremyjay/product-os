# Mounted Docs Extension

Demonstrates file resources, directory mounts, and static prompt templates.

The manifest exposes `docs/readme.md` as `docs://mounted-docs/readme`, mounts the same directory under `docs://mounted-docs/files`, and registers `mounted_docs_greeting`.

Covered by `tests/runtime_extensions.rs` resource, docs search, and prompt tests.
