#!/usr/bin/env python3
"""
Script to fix implicit clone warnings by replacing .to_owned() with .clone()
when called on references to owned types.
"""

import re
import sys
from pathlib import Path

def fix_implicit_clones_in_file(file_path):
    """Fix implicit clone warnings in a Rust file."""
    with open(file_path, 'r') as f:
        content = f.read()
    
    original_content = content
    changes = 0
    
    # Pattern 1: .to_owned() after method calls on references
    # Example: value.get(x).unwrap().to_owned()
    patterns = [
        (r'\.unwrap\(\)\.to_owned\(\)', '.unwrap().clone()'),
        (r'\.as_ref\(\)\.to_owned\(\)', '.as_ref().cloned()'),
    ]
    
    for pattern, replacement in patterns:
        new_content = re.sub(pattern, replacement, content)
        if new_content != content:
            changes += len(re.findall(pattern, content))
            content = new_content
    
    if content != original_content:
        with open(file_path, 'w') as f:
            f.write(content)
        return changes
    return 0

def main():
    src_dir = Path("src")
    
    if not src_dir.exists():
        print("Error: src directory not found")
        sys.exit(1)
    
    rust_files = list(src_dir.glob("*.rs"))
    total_changes = 0
    
    print(f"Processing {len(rust_files)} Rust files...")
    
    for rust_file in rust_files:
        changes = fix_implicit_clones_in_file(rust_file)
        if changes > 0:
            print(f"  {rust_file.name}: {changes} changes")
            total_changes += changes
    
    print(f"\nTotal changes: {total_changes}")
    
    if total_changes > 0:
        print("\nRun 'cargo build' to verify changes")
    
    return 0

if __name__ == "__main__":
    sys.exit(main())




