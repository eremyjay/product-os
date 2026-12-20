//! Print job processor trait.
//!
//! This module defines the `ProductOSIPPProcessor` trait which allows
//! custom implementations for handling print job data and cancellation.

use async_trait::async_trait;
use product_os_utilities::ProductOSError;

/// A trait for implementing custom print job processing.
///
/// Implement this trait to define how print jobs are processed and cancelled.
/// The processor is called when the IPP server receives print jobs or cancellation requests.
///
/// # Thread Safety
///
/// Implementations must be `Send + Sync` as they may be called from multiple threads.
///
/// # Examples
///
/// ```rust
/// use product_os_print_server::ProductOSIPPProcessor;
/// use async_trait::async_trait;
/// use product_os_utilities::ProductOSError;
///
/// struct FileProcessor {
///     output_dir: std::path::PathBuf,
/// }
///
/// #[async_trait]
/// impl ProductOSIPPProcessor for FileProcessor {
///     async fn process(&self, id: usize, data: Vec<u8>) -> Result<(), ProductOSError> {
///         // Write print job to file
///         let filename = self.output_dir.join(format!("job_{}.pdf", id));
///         std::fs::write(filename, data)
///             .map_err(|e| ProductOSError::GenericError(e.to_string()))?;
///         Ok(())
///     }
///
///     async fn cancel(&self, id: usize) -> Result<(), ProductOSError> {
///         // Delete the job file if it exists
///         let filename = self.output_dir.join(format!("job_{}.pdf", id));
///         let _ = std::fs::remove_file(filename);
///         Ok(())
///     }
/// }
/// ```
#[async_trait]
pub trait ProductOSIPPProcessor: Sync + Send {
    /// Process a print job.
    ///
    /// Called when a new print job is received. Implement to handle the job data
    /// (e.g., save to file, send to physical printer, convert to PDF).
    ///
    /// # Arguments
    ///
    /// * `id` - A unique identifier for this print job
    /// * `data` - The raw print job data (typically PostScript, PDF, or other printer format)
    ///
    /// # Returns
    ///
    /// * `Ok(())` if the job was processed successfully
    /// * `Err(ProductOSError)` if processing failed
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use product_os_print_server::ProductOSIPPProcessor;
    /// # use async_trait::async_trait;
    /// # use product_os_utilities::ProductOSError;
    /// struct LoggingProcessor;
    ///
    /// #[async_trait]
    /// impl ProductOSIPPProcessor for LoggingProcessor {
    ///     async fn process(&self, id: usize, data: Vec<u8>) -> Result<(), ProductOSError> {
    ///         println!("Processing job {} ({} bytes)", id, data.len());
    ///         // Actual processing logic here
    ///         Ok(())
    ///     }
    ///     # async fn cancel(&self, _id: usize) -> Result<(), ProductOSError> { Ok(()) }
    /// }
    /// ```
    async fn process(&self, id: usize, data: Vec<u8>) -> Result<(), ProductOSError>;

    /// Cancel a print job.
    ///
    /// Called on cancellation request. Implement to clean up associated resources.
    ///
    /// # Arguments
    ///
    /// * `id` - The unique identifier of the job to cancel
    ///
    /// # Returns
    ///
    /// * `Ok(())` if the job was cancelled successfully
    /// * `Err(ProductOSError)` if cancellation failed
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use product_os_print_server::ProductOSIPPProcessor;
    /// # use async_trait::async_trait;
    /// # use product_os_utilities::ProductOSError;
    /// struct LoggingProcessor;
    ///
    /// #[async_trait]
    /// impl ProductOSIPPProcessor for LoggingProcessor {
    ///     # async fn process(&self, _id: usize, _data: Vec<u8>) -> Result<(), ProductOSError> { Ok(()) }
    ///     async fn cancel(&self, id: usize) -> Result<(), ProductOSError> {
    ///         println!("Cancelling job {}", id);
    ///         // Cancellation logic here
    ///         Ok(())
    ///     }
    /// }
    /// ```
    async fn cancel(&self, id: usize) -> Result<(), ProductOSError>;
}
