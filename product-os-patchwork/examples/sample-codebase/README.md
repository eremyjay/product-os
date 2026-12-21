# Patchwork sample codebase

This Rust crate contains a small library and command-line application.
The files provide a project for the workflows in [Patchwork](../../README.md).

To create a repository from a copy of the project, run the following in the
project directory.

```sh
pw init
pw include .patchworkignore Cargo.lock Cargo.toml README.md src/lib.rs src/main.rs tests/messages.rs
pw record -m "sample baseline"
```

Use `pw thread create` to create a thread and `pw weave preview` to inspect
a proposed merge. See [Operations](../../OPERATIONS.md) for Workloom,
thread exchange and recovery commands.
