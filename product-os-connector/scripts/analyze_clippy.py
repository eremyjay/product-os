#!/usr/bin/env python3
"""
Script to automatically fix clippy warnings by parsing clippy's JSON output.
"""

import json
import subprocess
import sys
from pathlib import Path
from collections import defaultdict

def get_clippy_warnings():
    """Get clippy warnings in JSON format."""
    print("Running clippy to collect warnings...")
    result = subprocess.run(
        ["cargo", "clippy", "--all-features", "--message-format=json"],
        capture_output=True,
        text=True
    )
    
    warnings = []
    for line in result.stdout.splitlines():
        try:
            msg = json.loads(line)
            if msg.get("reason") == "compiler-message":
                message = msg.get("message", {})
                if message.get("level") == "warning":
                    warnings.append(message)
        except json.JSONDecodeError:
            continue
    
    return warnings

def categorize_warnings(warnings):
    """Categorize warnings by type."""
    categories = defaultdict(list)
    
    for warning in warnings:
        code = warning.get("code", {}).get("code", "unknown")
        message_text = warning.get("message", "")
        
        # Skip dependency warnings
        spans = warning.get("spans", [])
        if spans:
            file_name = spans[0].get("file_name", "")
            if "product-os-connector" not in file_name:
                continue
        
        categories[code].append(warning)
    
    return categories

def print_warning_summary(categories):
    """Print summary of warnings by category."""
    print("\n" + "="*70)
    print("CLIPPY WARNING SUMMARY")
    print("="*70)
    
    total = sum(len(warns) for warns in categories.values())
    print(f"\nTotal warnings: {total}\n")
    
    for code, warns in sorted(categories.items(), key=lambda x: len(x[1]), reverse=True):
        if warns:
            sample = warns[0].get("message", "")
            print(f"{code:40} {len(warns):4} - {sample[:50]}")
    
    return total

def main():
    print("Clippy Warning Analysis Tool")
    print("="*70)
    
    warnings = get_clippy_warnings()
    print(f"Collected {len(warnings)} total warnings")
    
    categories = categorize_warnings(warnings)
    total = print_warning_summary(categories)
    
    print("\n" + "="*70)
    print(f"Total product-os-connector warnings: {sum(len(w) for w in categories.values())}")
    print("="*70)
    
    # Save detailed output
    output_file = "clippy_warnings_detailed.json"
    with open(output_file, 'w') as f:
        json.dump({
            "total": total,
            "categories": {k: [w.get("message") for w in v] for k, v in categories.items()}
        }, f, indent=2)
    
    print(f"\nDetailed output saved to: {output_file}")

if __name__ == "__main__":
    main()




