#!/usr/bin/env bash
# Script to automatically apply all possible clippy fixes

set -e

echo "=================================="
echo "Applying Clippy Fixes Iteratively"
echo "=================================="

CRATE_ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$CRATE_ROOT"

# Count initial warnings
INITIAL=$(cargo clippy --release --all-features 2>&1 | grep "^warning:" | grep -v "product-os-" | wc -l | xargs)
echo "Initial warnings: $INITIAL"

# Try to apply fixes multiple times as some fixes reveal others
for i in {1..10}; do
    echo ""
    echo "=== Iteration $i ==="
    
    # Apply lib fixes
    cargo clippy --release --fix --lib -p product-os-connector --allow-dirty --allow-no-vcs --all-features 2>&1 | tail -5
    
    # Apply test fixes  
    cargo clippy --release --fix --tests -p product-os-connector --allow-dirty --allow-no-vcs --all-features 2>&1 | tail -5
    
    # Count current warnings
    CURRENT=$(cargo clippy --release --all-features 2>&1 | grep "^warning:" | grep -v "product-os-" | wc -l | xargs)
    echo "Current warnings: $CURRENT"
    
    # If no change, we're done
    if [ "$CURRENT" -eq "$PREV" ] 2>/dev/null; then
        echo "No more auto-fixable warnings"
        break
    fi
    
    PREV=$CURRENT
done

echo ""
echo "=================================="
echo "Final warnings: $CURRENT"
echo "Fixed: $(($INITIAL - $CURRENT))"
echo "=================================="




