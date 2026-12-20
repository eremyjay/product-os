use product_os_utilities::ProductOSError;
use url::Url;

/// Return a canonical `file://` URL for an existing local regular file.
pub(crate) fn validate_local_file_url(url: &Url) -> Result<Url, ProductOSError> {
    if url.scheme() != "file" {
        return Err(ProductOSError::GenericError(
            "expected a file:// URL".into(),
        ));
    }
    if url.host_str().is_some_and(|host| !host.is_empty())
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(ProductOSError::GenericError(
            "file:// URLs must refer to a local path without credentials".into(),
        ));
    }

    let path = url.to_file_path().map_err(|_| {
        ProductOSError::GenericError("file:// URL does not contain a valid local path".into())
    })?;
    let canonical_path = std::fs::canonicalize(&path).map_err(|error| {
        ProductOSError::GenericError(format!("local file could not be opened: {error}"))
    })?;
    if !canonical_path.is_file() {
        return Err(ProductOSError::GenericError(
            "file:// URL must point to an existing regular file".into(),
        ));
    }

    let mut canonical_url = Url::from_file_path(canonical_path).map_err(|_| {
        ProductOSError::GenericError("local file path cannot be represented as a URL".into())
    })?;
    canonical_url.set_query(url.query());
    canonical_url.set_fragment(url.fragment());
    Ok(canonical_url)
}
