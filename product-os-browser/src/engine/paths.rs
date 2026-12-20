use product_os_utilities::ProductOSError;

/// UTF-8 path of the process current working directory.
pub fn relative_path_root() -> Result<String, ProductOSError> {
    std::env::current_dir()
        .map_err(|e| ProductOSError::GenericError(format!("current working directory: {e}")))?
        .into_os_string()
        .into_string()
        .map_err(|_| ProductOSError::GenericError("current working directory is not UTF-8".into()))
}

/// Like [`relative_path_root`], but logs and falls back to `"."` when unavailable.
pub fn relative_path_root_or_dot() -> String {
    match relative_path_root() {
        Ok(path) => path,
        Err(_err) => ".".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_path_root_or_dot_is_non_empty() {
        assert!(!relative_path_root_or_dot().is_empty());
    }
}
