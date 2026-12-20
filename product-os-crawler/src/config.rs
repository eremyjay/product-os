//! Web crawler configuration

use product_os_configuration::ProductOSConfig;
use serde::{Deserialize, Serialize};

/// Web crawler configuration
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Crawler {
    /// Link chain depth for crawling
    pub link_chain_depth: usize,
    /// Focus crawl depth
    pub focus_depth: usize,
    /// Deep crawl depth
    pub deep_depth: usize,
    /// Broad-deep crawl breadth
    pub broad_deep_breadth: usize,
    /// Broad-deep crawl depth
    pub broad_deep_depth: usize,
    /// Crawl delay in milliseconds
    pub crawl_delay: u32,
    /// Deep crawl delay in milliseconds
    pub deep_crawl_delay: u32,
    /// Broad-deep crawl delay in milliseconds
    pub broad_deep_crawl_delay: u32,
    /// Maximum concurrent crawls
    pub max_concurrent_crawls: usize,
    /// Revisit delay in seconds
    pub revisit_delay: u32,
    /// Revisit score threshold
    pub revisit_score: u32,
    /// Domain chunk size for processing
    pub domain_chunk_size: u32,
    /// DNS resolver timeout in milliseconds
    pub resolver_timeout: u32,
    /// Crawler seeder configuration
    pub seeder: CrawlerSeeder,
    /// HTTP method to use
    pub method: String,
    /// Randomization factor
    pub randomiser: i32,
    /// Enable page processing
    pub do_processing: bool,
    /// Enable automated actions
    pub do_acting: bool,
    /// Enable page scoring
    pub do_scoring: bool,
    /// Enable link following
    pub do_following: bool,
    /// Enable page scrolling
    pub do_scrolls: bool,
    /// Enable automated clicking
    pub do_clicks: bool,
    /// Idle check frequency in seconds
    pub idle_check_frequency: i32,
    /// Idle timeout in seconds
    pub idle_timeout: i32,
    /// Pause crawling
    pub pause: bool,
    /// Path to kill list file (domains to avoid)
    pub kill_list: String,
}

impl ProductOSConfig for Crawler {
    const SECTION_KEY: &'static str = "crawler";
}

/// Crawler seeder configuration for queue management
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CrawlerSeeder {
    /// Number of seeder instances
    pub instances: usize,
    /// Enable multiple seeder instances
    pub multi_instance: bool,
    /// Minimum queue wait time in milliseconds
    pub queue_wait_min: usize,
    /// Maximum queue wait time in milliseconds
    pub queue_wait_max: usize,
    /// Throttling configuration
    pub throttling: CrawlerThrottling,
    /// Seed frequency in seconds
    pub seed_frequency: u32,
}

/// Crawler throttling configuration for rate limiting
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CrawlerThrottling {
    /// Enable throttling
    pub enable: bool,
    /// Default request frequency
    pub default_frequency: u32,
    /// Default request rate
    pub default_rate: u32,
    /// Default wait time in milliseconds
    pub default_wait: u32,
    /// Frequency limit threshold
    pub frequency_limit: u32,
    /// Rate limit threshold
    pub rate_limit: u32,
    /// Wait limit threshold
    pub wait_limit: u32,
    /// Threshold for tightening throttling
    pub change_tight_threshold: u32,
    /// Threshold for loosening throttling
    pub change_loose_threshold: u32,
    /// Range for tight throttling adjustment
    pub change_tight_range: u32,
    /// Range for loose throttling adjustment
    pub change_loose_range: u32,
    /// Throttling multiplier
    pub multiplier: u32,
    /// Enable automatic throttling adjustment
    pub auto_adjust: bool,
}
