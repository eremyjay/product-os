//! Error types for content setup operations

use product_os_store::ProductOSStoreError;
use std::fmt;

/// Errors that can occur during content setup operations
#[derive(Debug)]
pub enum ContentSetupError {
    /// Error accessing or reading from the file system
    FileSystemError {
        /// Path that caused the error
        path: String,
        /// Underlying error message
        message: String,
    },
    
    /// Error interacting with the database store
    StoreError(ProductOSStoreError),
    
    /// Error parsing configuration or content files
    ParseError {
        /// File that caused the error
        file: String,
        /// Description of the parsing issue
        message: String,
    },
    
    /// Error with content structure or format
    ContentError {
        /// Description of the content issue
        message: String,
    },
    
    /// Error generating unique identifiers
    IdGenerationError {
        /// Description of the ID generation issue
        message: String,
    },
}

impl fmt::Display for ContentSetupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FileSystemError { path, message } => {
                write!(f, "File system error at '{path}': {message}")
            }
            Self::StoreError(e) => write!(f, "Database store error: {e:?}"),
            Self::ParseError { file, message } => {
                write!(f, "Parse error in '{file}': {message}")
            }
            Self::ContentError { message } => write!(f, "Content error: {message}"),
            Self::IdGenerationError { message } => write!(f, "ID generation error: {message}"),
        }
    }
}

impl std::error::Error for ContentSetupError {}

impl From<ProductOSStoreError> for ContentSetupError {
    fn from(error: ProductOSStoreError) -> Self {
        Self::StoreError(error)
    }
}

impl From<std::io::Error> for ContentSetupError {
    fn from(error: std::io::Error) -> Self {
        Self::FileSystemError {
            path: String::from("unknown"),
            message: error.to_string(),
        }
    }
}

impl From<serde_json::Error> for ContentSetupError {
    fn from(error: serde_json::Error) -> Self {
        Self::ParseError {
            file: String::from("unknown"),
            message: error.to_string(),
        }
    }
}

// For backwards compatibility, allow conversion to ProductOSStoreError
impl From<ContentSetupError> for ProductOSStoreError {
    fn from(error: ContentSetupError) -> Self {
        match error {
            ContentSetupError::StoreError(e) => e,
            other => ProductOSStoreError::ConnectionError(other.to_string()),
        }
    }
}




