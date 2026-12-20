//! Runtime detection for script files.
//!
//! Determines the appropriate interpreter or compiler for a source file by
//! inspecting the shebang line and falling back to file extension mapping.
//!
//! Supports both interpreted languages (Python, Node, Bash, Ruby, etc.) and
//! compiled languages (Rust, C, C++, Java, etc.) via [`RuntimeAction`].

use std::io::BufRead;
use std::path::Path;

/// Describes how to execute a source file.
#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeAction {
    /// Interpreted: run directly with this interpreter.
    /// e.g. `("python3", vec![])` -- execute as `python3 <file>`
    Interpret(String, Vec<String>),

    /// Compiled: compile first, then run the output binary.
    ///
    /// Fields:
    /// - `compiler`: the compiler program (e.g. `rustc`, `cc`, `javac`)
    /// - `compile_args`: extra flags passed before the source file
    /// - `output_flag`: flag used to name the output (e.g. `"-o"`, empty if auto-named)
    /// - `run_prefix`: optional program to run the output (e.g. `"java"` for `.class` files)
    CompileAndRun {
        compiler: String,
        compile_args: Vec<String>,
        output_flag: String,
        run_prefix: Option<String>,
    },
}

/// Detect the runtime action needed to execute a source file.
///
/// Returns `Some(RuntimeAction)` for both interpreted and compiled languages,
/// or `None` if the file type is unrecognised.
///
/// Detection order:
/// 1. Shebang line (`#!...`) -- always treated as `Interpret`
/// 2. File extension mapping
pub fn detect_runtime_action(path: &Path) -> Option<RuntimeAction> {
    if let Some((prog, args)) = detect_from_shebang(path) {
        return Some(RuntimeAction::Interpret(prog, args));
    }
    detect_action_from_extension(path)
}

/// Legacy function: detect interpreter and arguments.
///
/// Returns `Some((program, args))` for interpreted languages only; compiled
/// languages return `None` (use [`detect_runtime_action`] instead).
pub fn detect_runtime(path: &Path) -> Option<(String, Vec<String>)> {
    match detect_runtime_action(path) {
        Some(RuntimeAction::Interpret(prog, args)) => Some((prog, args)),
        _ => None,
    }
}

fn detect_from_shebang(path: &Path) -> Option<(String, Vec<String>)> {
    let file = std::fs::File::open(path).ok()?;
    let reader = std::io::BufReader::new(file);
    let first_line = reader.lines().next()?.ok()?;
    let first_line = first_line.trim();

    if !first_line.starts_with("#!") {
        return None;
    }

    let shebang = first_line.trim_start_matches("#!").trim();

    // Handle `#!/usr/bin/env <interpreter> [args]`
    if shebang.starts_with("/usr/bin/env ") || shebang.starts_with("/bin/env ") {
        let rest = shebang
            .trim_start_matches("/usr/bin/env ")
            .trim_start_matches("/bin/env ")
            .trim();
        let parts: Vec<&str> = rest.split_whitespace().collect();
        if parts.is_empty() {
            return None;
        }
        let program = parts[0].to_string();
        let args: Vec<String> = parts[1..].iter().map(|s| s.to_string()).collect();
        return Some((program, args));
    }

    // Handle direct interpreter path like `#!/bin/bash` or `#!/usr/bin/python3 -u`
    let parts: Vec<&str> = shebang.split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }
    let program = parts[0].to_string();
    let args: Vec<String> = parts[1..].iter().map(|s| s.to_string()).collect();
    Some((program, args))
}

fn detect_action_from_extension(path: &Path) -> Option<RuntimeAction> {
    let ext = path.extension()?.to_str()?;
    match ext {
        // -- Interpreted languages --
        "py" => Some(RuntimeAction::Interpret("python3".into(), vec![])),
        "sh" | "bash" => Some(RuntimeAction::Interpret("bash".into(), vec![])),
        "js" | "mjs" => Some(RuntimeAction::Interpret("node".into(), vec![])),
        // Default to ts-node for ad hoc scripts; callers can override by shebang.
        "ts" => Some(RuntimeAction::Interpret(
            "npx".into(),
            vec!["ts-node".into()],
        )),
        "rb" => Some(RuntimeAction::Interpret("ruby".into(), vec![])),
        "pl" => Some(RuntimeAction::Interpret("perl".into(), vec![])),
        "go" => Some(RuntimeAction::Interpret("go".into(), vec!["run".into()])),
        "lua" => Some(RuntimeAction::Interpret("lua".into(), vec![])),
        "php" => Some(RuntimeAction::Interpret("php".into(), vec![])),
        "r" | "R" => Some(RuntimeAction::Interpret("Rscript".into(), vec![])),
        "dart" => Some(RuntimeAction::Interpret("dart".into(), vec!["run".into()])),
        "exs" => Some(RuntimeAction::Interpret("elixir".into(), vec![])),
        "swift" => Some(RuntimeAction::Interpret("swift".into(), vec![])),
        "kts" => Some(RuntimeAction::Interpret(
            "kotlinc".into(),
            vec!["-script".into()],
        )),

        // -- Compiled languages --
        "rs" => Some(RuntimeAction::CompileAndRun {
            compiler: "rustc".into(),
            compile_args: vec!["--edition".into(), "2024".into()],
            output_flag: "-o".into(),
            run_prefix: None,
        }),
        "c" => Some(RuntimeAction::CompileAndRun {
            compiler: "cc".into(),
            compile_args: vec![],
            output_flag: "-o".into(),
            run_prefix: None,
        }),
        "cpp" | "cc" | "cxx" => Some(RuntimeAction::CompileAndRun {
            compiler: "c++".into(),
            compile_args: vec![],
            output_flag: "-o".into(),
            run_prefix: None,
        }),
        "java" => Some(RuntimeAction::CompileAndRun {
            compiler: "javac".into(),
            compile_args: vec![],
            output_flag: String::new(),
            run_prefix: Some("java".into()),
        }),
        "hs" => Some(RuntimeAction::Interpret("runghc".into(), vec![])),
        "kt" => Some(RuntimeAction::CompileAndRun {
            compiler: "kotlinc".into(),
            compile_args: vec![],
            output_flag: "-d".into(),
            run_prefix: Some("kotlin".into()),
        }),

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_temp_script(name: &str, contents: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(contents.as_bytes()).unwrap();
        dir
    }

    #[test]
    fn detect_python_shebang_env() {
        let dir = write_temp_script("test.py", "#!/usr/bin/env python3\nprint('hi')\n");
        let (prog, args) = detect_runtime(&dir.path().join("test.py")).unwrap();
        assert_eq!(prog, "python3");
        assert!(args.is_empty());
    }

    #[test]
    fn detect_bash_shebang_direct() {
        let dir = write_temp_script("test.sh", "#!/bin/bash\necho hi\n");
        let (prog, args) = detect_runtime(&dir.path().join("test.sh")).unwrap();
        assert_eq!(prog, "/bin/bash");
        assert!(args.is_empty());
    }

    #[test]
    fn detect_shebang_with_args() {
        let dir = write_temp_script("test.py", "#!/usr/bin/env python3 -u\nprint('hi')\n");
        let (prog, args) = detect_runtime(&dir.path().join("test.py")).unwrap();
        assert_eq!(prog, "python3");
        assert_eq!(args, vec!["-u"]);
    }

    #[test]
    fn detect_python_by_extension() {
        let dir = write_temp_script("hello.py", "print('hi')\n");
        let (prog, args) = detect_runtime(&dir.path().join("hello.py")).unwrap();
        assert_eq!(prog, "python3");
        assert!(args.is_empty());
    }

    #[test]
    fn detect_bash_by_extension() {
        let dir = write_temp_script("hello.sh", "echo hi\n");
        let (prog, _) = detect_runtime(&dir.path().join("hello.sh")).unwrap();
        assert_eq!(prog, "bash");
    }

    #[test]
    fn detect_node_by_extension() {
        let dir = write_temp_script("hello.js", "console.log('hi')\n");
        let (prog, _) = detect_runtime(&dir.path().join("hello.js")).unwrap();
        assert_eq!(prog, "node");
    }

    #[test]
    fn detect_ruby_by_extension() {
        let dir = write_temp_script("hello.rb", "puts 'hi'\n");
        let (prog, _) = detect_runtime(&dir.path().join("hello.rb")).unwrap();
        assert_eq!(prog, "ruby");
    }

    #[test]
    fn detect_perl_by_extension() {
        let dir = write_temp_script("hello.pl", "print 'hi'\n");
        let (prog, _) = detect_runtime(&dir.path().join("hello.pl")).unwrap();
        assert_eq!(prog, "perl");
    }

    #[test]
    fn detect_go_by_extension() {
        let dir = write_temp_script("hello.go", "package main\n");
        let (prog, args) = detect_runtime(&dir.path().join("hello.go")).unwrap();
        assert_eq!(prog, "go");
        assert_eq!(args, vec!["run"]);
    }

    #[test]
    fn detect_unknown_extension_returns_none() {
        let dir = write_temp_script("hello.xyz", "stuff\n");
        assert!(detect_runtime(&dir.path().join("hello.xyz")).is_none());
    }

    #[test]
    fn detect_rs_returns_none_for_legacy() {
        let dir = write_temp_script("hello.rs", "fn main() {}\n");
        // Legacy detect_runtime returns None for compiled languages
        assert!(detect_runtime(&dir.path().join("hello.rs")).is_none());
    }

    #[test]
    fn detect_rs_returns_compile_and_run() {
        let dir = write_temp_script("hello.rs", "fn main() {}\n");
        let action = detect_runtime_action(&dir.path().join("hello.rs")).unwrap();
        match action {
            RuntimeAction::CompileAndRun {
                compiler,
                compile_args,
                output_flag,
                run_prefix,
            } => {
                assert_eq!(compiler, "rustc");
                assert!(compile_args.contains(&"--edition".to_string()));
                assert_eq!(output_flag, "-o");
                assert!(run_prefix.is_none());
            }
            _ => panic!("Expected CompileAndRun for .rs"),
        }
    }

    #[test]
    fn detect_c_returns_compile_and_run() {
        let dir = write_temp_script("hello.c", "int main() { return 0; }\n");
        let action = detect_runtime_action(&dir.path().join("hello.c")).unwrap();
        match action {
            RuntimeAction::CompileAndRun {
                compiler,
                output_flag,
                ..
            } => {
                assert_eq!(compiler, "cc");
                assert_eq!(output_flag, "-o");
            }
            _ => panic!("Expected CompileAndRun for .c"),
        }
    }

    #[test]
    fn detect_cpp_returns_compile_and_run() {
        let dir = write_temp_script("hello.cpp", "int main() { return 0; }\n");
        let action = detect_runtime_action(&dir.path().join("hello.cpp")).unwrap();
        match action {
            RuntimeAction::CompileAndRun { compiler, .. } => assert_eq!(compiler, "c++"),
            _ => panic!("Expected CompileAndRun for .cpp"),
        }
    }

    #[test]
    fn detect_java_returns_compile_and_run() {
        let dir = write_temp_script(
            "Hello.java",
            "public class Hello { public static void main(String[] a) {} }\n",
        );
        let action = detect_runtime_action(&dir.path().join("Hello.java")).unwrap();
        match action {
            RuntimeAction::CompileAndRun {
                compiler,
                run_prefix,
                ..
            } => {
                assert_eq!(compiler, "javac");
                assert_eq!(run_prefix, Some("java".into()));
            }
            _ => panic!("Expected CompileAndRun for .java"),
        }
    }

    #[test]
    fn detect_lua_by_extension() {
        let dir = write_temp_script("hello.lua", "print('hi')\n");
        let (prog, _) = detect_runtime(&dir.path().join("hello.lua")).unwrap();
        assert_eq!(prog, "lua");
    }

    #[test]
    fn detect_php_by_extension() {
        let dir = write_temp_script("hello.php", "<?php echo 'hi'; ?>\n");
        let (prog, _) = detect_runtime(&dir.path().join("hello.php")).unwrap();
        assert_eq!(prog, "php");
    }

    #[test]
    fn detect_r_by_extension() {
        let dir = write_temp_script("hello.r", "print('hi')\n");
        let (prog, _) = detect_runtime(&dir.path().join("hello.r")).unwrap();
        assert_eq!(prog, "Rscript");
    }

    #[test]
    fn detect_dart_by_extension() {
        let dir = write_temp_script("hello.dart", "void main() {}\n");
        let (prog, args) = detect_runtime(&dir.path().join("hello.dart")).unwrap();
        assert_eq!(prog, "dart");
        assert_eq!(args, vec!["run"]);
    }

    #[test]
    fn detect_elixir_by_extension() {
        let dir = write_temp_script("hello.exs", "IO.puts(\"hi\")\n");
        let (prog, _) = detect_runtime(&dir.path().join("hello.exs")).unwrap();
        assert_eq!(prog, "elixir");
    }

    #[test]
    fn detect_swift_by_extension() {
        let dir = write_temp_script("hello.swift", "print(\"hi\")\n");
        let (prog, _) = detect_runtime(&dir.path().join("hello.swift")).unwrap();
        assert_eq!(prog, "swift");
    }

    #[test]
    fn detect_kotlin_script_by_extension() {
        let dir = write_temp_script("hello.kts", "println(\"hi\")\n");
        let (prog, args) = detect_runtime(&dir.path().join("hello.kts")).unwrap();
        assert_eq!(prog, "kotlinc");
        assert_eq!(args, vec!["-script"]);
    }

    #[test]
    fn detect_haskell_by_extension() {
        let dir = write_temp_script("hello.hs", "main = putStrLn \"hi\"\n");
        let (prog, _) = detect_runtime(&dir.path().join("hello.hs")).unwrap();
        assert_eq!(prog, "runghc");
    }

    #[test]
    fn detect_no_shebang_no_ext_returns_none() {
        let dir = write_temp_script("Makefile", "all:\n\techo hi\n");
        assert!(detect_runtime(&dir.path().join("Makefile")).is_none());
    }

    #[test]
    fn shebang_takes_priority_over_extension() {
        let dir = write_temp_script("script.sh", "#!/usr/bin/env python3\nprint('hi')\n");
        let (prog, _) = detect_runtime(&dir.path().join("script.sh")).unwrap();
        assert_eq!(prog, "python3");
    }
}
