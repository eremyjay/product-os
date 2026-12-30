#!/usr/bin/env bash

set -uo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
check="${1:-test}"
if [[ $# -gt 0 ]]; then
    shift
fi

usage() {
    cat <<'USAGE'
Usage: scripts/check-crates.sh <test|clippy|geiger|miri|semgrep|fuzz> [crate ...]

With no crate names, test, clippy, and geiger run on every top-level
product-os-* crate. Fuzz runs every crate that has a fuzz/ directory. Miri
requires one or more crate names so you can target unsafe or input-parsing code.
Semgrep scans the whole repository by default; pass crate names to narrow it.

Crate names may be either directory names or Cargo package names.

Examples:
  scripts/check-crates.sh test
  scripts/check-crates.sh clippy product-os-urlencoding
  scripts/check-crates.sh miri product-os-urlencoding product-os-escp-parser
  scripts/check-crates.sh semgrep product-os-urlencoding
  FUZZ_TIME_SECONDS=300 scripts/check-crates.sh fuzz product-os-escp-parser
USAGE
}

case "$check" in
    test|clippy|geiger|miri|semgrep|fuzz) ;;
    -h|--help|help)
        usage
        exit 0
        ;;
    *)
        printf 'Unknown check: %s\n\n' "$check" >&2
        usage >&2
        exit 2
        ;;
esac

all_crate_dirs=()
while IFS= read -r manifest; do
    all_crate_dirs+=("$(dirname "$manifest")")
done < <(find "$repo_root" -mindepth 2 -maxdepth 2 -type f -path "$repo_root/product-os-*/Cargo.toml" | sort)

if [[ ${#all_crate_dirs[@]} -eq 0 ]]; then
    printf 'No top-level product-os-* Cargo manifests found under %s\n' "$repo_root" >&2
    exit 1
fi

package_name() {
    sed -n 's/^[[:space:]]*name[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$1/Cargo.toml" | head -n 1
}

crate_dirs=()
if [[ $# -eq 0 ]]; then
    if [[ "$check" == "miri" ]]; then
        printf 'Miri needs explicit crate names. Try: scripts/check-crates.sh miri product-os-urlencoding product-os-escp-parser\n' >&2
        exit 2
    fi
    crate_dirs=("${all_crate_dirs[@]}")
else
    for requested in "$@"; do
        found=""
        for dir in "${all_crate_dirs[@]}"; do
            if [[ "$(basename "$dir")" == "$requested" || "$(package_name "$dir")" == "$requested" ]]; then
                found="$dir"
                break
            fi
        done
        if [[ -z "$found" ]]; then
            printf 'Unknown crate: %s\n' "$requested" >&2
            exit 2
        fi
        crate_dirs+=("$found")
    done
fi

if [[ "$check" == "semgrep" ]]; then
    if ! command -v semgrep >/dev/null 2>&1; then
        printf 'Semgrep is not installed. Install it from https://semgrep.dev/docs/getting-started/\n' >&2
        exit 127
    fi
    cd "$repo_root"
    if [[ $# -eq 0 ]]; then
        exec semgrep scan --config p/rust --config p/security-audit --config p/secrets --error .
    fi
    exec semgrep scan --config p/rust --config p/security-audit --config p/secrets --error "${crate_dirs[@]}"
fi

case "$check" in
    geiger)
        if ! cargo geiger --version >/dev/null 2>&1; then
            printf 'cargo-geiger is not installed. Install it with: cargo install --locked cargo-geiger\n' >&2
            exit 127
        fi
        ;;
    miri)
        if ! cargo +nightly miri --version >/dev/null 2>&1; then
            printf 'Miri is not ready. Run: rustup toolchain install nightly && rustup +nightly component add miri\n' >&2
            exit 127
        fi
        ;;
    fuzz)
        if ! cargo +nightly fuzz --version >/dev/null 2>&1; then
            printf 'cargo-fuzz is not ready. Run: rustup toolchain install nightly && cargo install --locked cargo-fuzz\n' >&2
            exit 127
        fi
        ;;
esac

cd "$repo_root"

run_fuzz_targets() {
    local dir="$1"
    local label="$2"
    local fuzz_dir="$dir/fuzz"
    local fuzz_time="${FUZZ_TIME_SECONDS:-60}"
    local targets=()
    local target_list
    local target

    if [[ ! -f "$fuzz_dir/Cargo.toml" ]]; then
        printf 'Skipping %s: no fuzz/Cargo.toml\n' "$label"
        return 2
    fi
    if [[ ! "$fuzz_time" =~ ^[1-9][0-9]*$ ]]; then
        printf 'FUZZ_TIME_SECONDS must be a positive integer (got %s)\n' "$fuzz_time" >&2
        return 1
    fi

    if ! target_list="$(cd "$dir" && cargo +nightly fuzz list)"; then
        printf 'Could not list fuzz targets for %s\n' "$label" >&2
        return 1
    fi
    while IFS= read -r target; do
        [[ -n "$target" ]] && targets+=("$target")
    done <<< "$target_list"

    if [[ ${#targets[@]} -eq 0 ]]; then
        printf 'Skipping %s: no cargo-fuzz targets found\n' "$label"
        return 2
    fi

    for target in "${targets[@]}"; do
        printf '    fuzz target %s for up to %s seconds\n' "$target" "$fuzz_time"
        (cd "$dir" && cargo +nightly fuzz run "$target" --release -- -max_total_time="$fuzz_time") || return $?
    done
}

run_crate_check() {
    local dir="$1"
    local manifest="$dir/Cargo.toml"
    local label
    label="$(package_name "$dir")"

    printf '\n==> %s: %s\n' "$check" "$label"
    case "$check" in
        test)
            cargo test --release --manifest-path "$manifest"
            ;;
        clippy)
            cargo clippy --release --manifest-path "$manifest" --all-targets -- -W clippy::pedantic
            ;;
        geiger)
            (cd "$dir" && cargo geiger)
            ;;
        miri)
            cargo +nightly miri test --release --manifest-path "$manifest"
            ;;
        fuzz)
            run_fuzz_targets "$dir" "$label"
            ;;
    esac
}

failed=()
skipped=()
passed=0

for dir in "${crate_dirs[@]}"; do
    if run_crate_check "$dir"; then
        passed=$((passed + 1))
    else
        status=$?
        if [[ "$check" == "fuzz" && "$status" -eq 2 ]]; then
            skipped+=("$(package_name "$dir")")
        else
            failed+=("$(package_name "$dir")")
        fi
    fi
done

printf '\n%s: %s crate(s) passed' "$check" "$passed"
if [[ ${#skipped[@]} -gt 0 ]]; then
    printf ', %s skipped' "${#skipped[@]}"
fi
if [[ ${#failed[@]} -gt 0 ]]; then
    printf ', %s failed\n' "${#failed[@]}" >&2
    printf 'Failed crates: %s\n' "${failed[*]}" >&2
    exit 1
fi
printf '\n'
