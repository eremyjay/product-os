# Bot Detection Configuration Examples

This directory contains example configurations for different use cases of the product-os-browser bot detection avoidance features.

## Configuration Files

### 1. `maximum_stealth.json`

Enables all bot detection options, including popup handling and randomized delays.

**Settings**
- All bot detection features enabled
- Extended popup selector list
- Human-like timing with gaussian noise
- Suitable for: E-commerce scraping, competitive analysis, production automation

**Timing**
- Slowest execution (most delays and checks)
- More delays and checks than the other configurations

### 2. `performance_mode.json`

Enables script injection with minimal delays for internal applications and simple sites.

**Settings**
- Only stealth script injection enabled
- Popup handling disabled
- Minimal timing delays
- Suitable for: Testing, internal tools, simple automation tasks

**Timing**
- May be detectable on protected sites

### 3. `debugging_mode.json`

Enables predictable timing for development and debugging.

**Settings**
- Essential features enabled (popup handling, input verification)
- No random delays (predictable timing)
- Basic popup selectors
- Suitable for: Development, debugging, integration testing

**Timing**
- Predictable execution timing
- Some anti-detection features enabled

## Usage

### In Rust Code

```rust
use product_os_configuration::{BotDetectionFeatures, PopupSelectors, HumanBehavior};
use std::fs;

// Load configuration from file
let config_str = fs::read_to_string("examples/configs/maximum_stealth.json")?;
let features: BotDetectionFeatures = serde_json::from_str(&config_str)?;
```

### In Configuration Files

Include these in your main browser configuration:

```json
{
  "browser": {
    "bot_detection_features": {
      // ... copy from one of the example files
    },
    "popup_selectors": {
      // ... copy from one of the example files
    },
    "human_behavior": {
      // ... copy from one of the example files
    }
  }
}
```

## Customization

### Adding Site-Specific Popup Selectors

```json
{
  "popup_selectors": {
    "common": [ /* ... */ ],
    "site_specific": {
      "example.com": [
        "#specific-popup-close",
        ".site-modal-dismiss"
      ],
      "another-site.com": [
        "button[data-test='accept-cookies']",
        ".privacy-banner button.accept"
      ]
    }
  }
}
```

### Adjusting Human Behavior Timing

For longer delays:

```json
{
  "human_behavior": {
    "typing_min_ms": 100,
    "typing_max_ms": 300,
    "action_delay_min_ms": 1000,
    "action_delay_max_ms": 3000,
    "gaussian_noise": true
  }
}
```

For shorter delays with random variation:

```json
{
  "human_behavior": {
    "typing_min_ms": 25,
    "typing_max_ms": 75,
    "action_delay_min_ms": 200,
    "action_delay_max_ms": 800,
    "gaussian_noise": true
  }
}
```

## Feature Flags Reference

| Feature | Impact on Performance | Impact on Stealth | Recommended For |
|---------|----------------------|-------------------|-----------------|
| `adaptive_popup_handling` | Medium | High | Sites with popups/modals |
| `verified_input_retry` | Medium | High | Forms and input fields |
| `enhanced_random_delays` | High | Very High | Maximum stealth |
| `response_monitoring` | Low | Medium | Sites with redirects |
| `stealth_script_injection` | Very Low | High | All scenarios |

## Configuration selection

1. **Start with maximum_stealth.json** for new projects and tune down as needed
2. **Use debugging_mode.json** during development to reduce unpredictability
3. **Switch to performance_mode.json** only for internal or non-protected sites
4. **Add site-specific popup selectors** as you encounter new popup patterns
5. **Monitor success rates** and adjust timing/features based on detection rates

## Testing Configurations

Test each configuration with your target sites:

```bash
# Run integration tests with specific config
cargo test --release --test bot_detection_tests -- --test-threads=1

# Run with maximum stealth config
CONFIG_FILE=examples/configs/maximum_stealth.json cargo run --release

# Run with performance mode
CONFIG_FILE=examples/configs/performance_mode.json cargo run --release
```

## Troubleshooting

### Still Getting Detected?

1. Increase timing delays (more human-like)
2. Enable all features in `bot_detection_features`
3. Add site-specific popup selectors
4. Check browser launch flags (in engine configuration)

### Too Slow?

1. Disable `enhanced_random_delays`
2. Reduce `action_delay_max_ms`
3. Disable `adaptive_popup_handling` if site has no popups
4. Consider using `performance_mode.json` as a starting point

### Unreliable Behavior?

1. Enable `verified_input_retry` for forms
2. Enable `response_monitoring` for sites with redirects
3. Add more popup selectors to `popup_selectors.common`
4. Use `debugging_mode.json` to isolate issues
