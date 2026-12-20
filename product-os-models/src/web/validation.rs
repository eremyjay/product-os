use super::{WebModelManifest, WebModelVariant, WEB_MANIFEST_SCHEMA_VERSION};
use std::fmt;

/// One manifest validation problem, including a JSON-style field path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    /// Field path associated with the problem.
    pub path: String,
    /// Human-readable explanation.
    pub message: String,
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

/// All issues found while validating a browser model manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestValidationError {
    /// Validation issues in stable traversal order.
    pub issues: Vec<ValidationIssue>,
}

impl fmt::Display for ManifestValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, issue) in self.issues.iter().enumerate() {
            if index > 0 {
                writeln!(f)?;
            }
            write!(f, "{issue}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ManifestValidationError {}

/// Check whether this crate build opted into a known browser runtime.
///
/// Each runtime requires both the `web` feature and its own runtime feature,
/// such as `web,web-transformers-js`. This only describes crate support; the
/// consuming browser application must still include the matching JavaScript package.
pub fn browser_runtime_enabled(runtime: &str) -> bool {
    match runtime {
        "webllm" => cfg!(feature = "web-webllm"),
        "transformers.js" => cfg!(feature = "web-transformers-js"),
        "onnxruntime-web" => cfg!(feature = "web-onnxruntime-web"),
        "wllama" => cfg!(feature = "web-wllama"),
        _ => false,
    }
}

/// Validate required fields and cross-field invariants without network or device access.
pub fn validate_manifest(manifest: &WebModelManifest) -> Result<(), ManifestValidationError> {
    let mut issues = Vec::new();
    let required = |value: &str, path: &str, issues: &mut Vec<ValidationIssue>| {
        if value.trim().is_empty() {
            issues.push(ValidationIssue {
                path: path.into(),
                message: "must not be empty".into(),
            });
        }
    };
    if manifest.schema_version != WEB_MANIFEST_SCHEMA_VERSION {
        issues.push(ValidationIssue {
            path: "schema_version".into(),
            message: format!(
                "unsupported schema version {}; supported version is {}",
                manifest.schema_version, WEB_MANIFEST_SCHEMA_VERSION
            ),
        });
    }
    required(&manifest.id, "id", &mut issues);
    required(&manifest.name, "name", &mut issues);
    required(&manifest.task, "task", &mut issues);
    if manifest.variants.is_empty() {
        issues.push(ValidationIssue {
            path: "variants".into(),
            message: "must contain at least one runtime variant".into(),
        });
    }
    let mut variant_ids = std::collections::BTreeSet::new();
    for (index, variant) in manifest.variants.iter().enumerate() {
        let base = format!("variants[{index}]");
        required(&variant.id, &format!("{base}.id"), &mut issues);
        required(&variant.runtime, &format!("{base}.runtime"), &mut issues);
        required(&variant.format, &format!("{base}.format"), &mut issues);
        if !variant.id.trim().is_empty() && !variant_ids.insert(variant.id.as_str()) {
            issues.push(ValidationIssue {
                path: format!("{base}.id"),
                message: "variant identifiers must be unique".into(),
            });
        }
        if variant.assets.is_empty() {
            issues.push(ValidationIssue {
                path: format!("{base}.assets"),
                message: "must contain at least one asset".into(),
            });
        }
        for (asset_index, asset) in variant.assets.iter().enumerate() {
            let asset_path = format!("{base}.assets[{asset_index}]");
            required(
                &asset.location,
                &format!("{asset_path}.location"),
                &mut issues,
            );
            required(&asset.role, &format!("{asset_path}.role"), &mut issues);
            if !asset.location.trim().is_empty() && !valid_asset_location(&asset.location) {
                issues.push(ValidationIssue { path: format!("{asset_path}.location"), message: "must be an http(s) URL or a safe package-relative path without credentials or parent-directory segments".into() });
            }
            if let Some(integrity) = &asset.integrity {
                if integrity.algorithm.eq_ignore_ascii_case("sha256")
                    && (integrity.value.len() != 64
                        || !integrity.value.chars().all(|c| c.is_ascii_hexdigit()))
                {
                    issues.push(ValidationIssue {
                        path: format!("{asset_path}.integrity.value"),
                        message: "sha256 must be a 64-character hexadecimal digest".into(),
                    });
                }
                required(
                    &integrity.algorithm,
                    &format!("{asset_path}.integrity.algorithm"),
                    &mut issues,
                );
                required(
                    &integrity.value,
                    &format!("{asset_path}.integrity.value"),
                    &mut issues,
                );
            }
        }
        if let Some(true) = variant.requirements.webgpu {
            if !variant.requirements.execution_providers.is_empty()
                && !variant
                    .requirements
                    .execution_providers
                    .iter()
                    .any(|provider| provider == "webgpu")
            {
                issues.push(ValidationIssue {
                    path: format!("{base}.requirements.execution_providers"),
                    message:
                        "WebGPU is required but `webgpu` is not listed as an execution provider"
                            .into(),
                });
            }
        }
        if matches!(manifest.task.as_str(), "chat" | "text-generation")
            && variant.capabilities.text_generation == Some(false)
        {
            issues.push(ValidationIssue {
                path: format!("{base}.capabilities.text_generation"),
                message: "cannot be false for a chat or text-generation task".into(),
            });
        }
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(ManifestValidationError { issues })
    }
}

/// Validate a manifest and ensure every declared runtime was enabled in this crate build.
///
/// Use [`validate_manifest`] alone when a tool should accept runtime-neutral manifests that
/// may target backends it does not execute. Use this function when the application needs to
/// confirm that all manifest variants can be handled by its enabled runtime set.
pub fn validate_manifest_for_enabled_runtimes(
    manifest: &WebModelManifest,
) -> Result<(), ManifestValidationError> {
    let mut issues = validate_manifest(manifest)
        .err()
        .map(|error| error.issues)
        .unwrap_or_default();
    for (index, variant) in manifest.variants.iter().enumerate() {
        if !browser_runtime_enabled(&variant.runtime) {
            issues.push(ValidationIssue {
                path: format!("variants[{index}].runtime"),
                message: format!(
                    "runtime '{}' is not enabled; enable web and its matching browser runtime feature",
                    variant.runtime
                ),
            });
        }
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(ManifestValidationError { issues })
    }
}

/// Find the first variant for `runtime` whose declared execution requirements allow one of the
/// caller's available providers. This is metadata filtering only; it does not inspect a device.
pub fn select_variant<'a>(
    manifest: &'a WebModelManifest,
    runtime: &str,
    available_providers: &[&str],
) -> Option<&'a WebModelVariant> {
    manifest.variants.iter().find(|variant| {
        if variant.runtime != runtime {
            return false;
        }
        let requirements = &variant.requirements;
        if requirements.webgpu == Some(true) && !available_providers.contains(&"webgpu") {
            return false;
        }
        requirements.execution_providers.is_empty()
            || requirements
                .execution_providers
                .iter()
                .any(|provider| available_providers.contains(&provider.as_str()))
    })
}

fn valid_asset_location(location: &str) -> bool {
    let location = location.trim();
    if location.chars().any(char::is_whitespace) {
        return false;
    }
    if let Some((scheme, remainder)) = location.split_once("://") {
        if !matches!(scheme, "https" | "http") {
            return false;
        }
        let authority = remainder.split('/').next().unwrap_or_default();
        if authority.is_empty() || authority.contains('@') {
            return false;
        }
        let query = location
            .split_once('?')
            .map(|(_, query)| query)
            .unwrap_or_default()
            .to_ascii_lowercase();
        return !["token=", "access_token=", "api_key=", "signature=", "sig="]
            .iter()
            .any(|secret| query.contains(secret));
    }
    if location.contains(":") || location.starts_with("//") || location.contains('\\') {
        return false;
    }
    !location.split('/').any(|segment| segment == "..")
}
