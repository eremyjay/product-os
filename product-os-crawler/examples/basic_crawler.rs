//! Basic crawler example
//!
//! This example demonstrates how to set up and use the crawler with minimal configuration.

use product_os_crawler::{CrawlMethod, Crawler};

#[tokio::main]
async fn main() {
    // Initialize tracing for logging
    tracing_subscriber::fmt::init();

    // Create configuration instances
    let crawler_config = product_os_crawler::config::Crawler::default();
    let browser_config = product_os_browser::Browser::default();
    let proxy = product_os_proxy::Proxy::new(product_os_proxy::NetworkProxy::default());
    let kv_store_config = product_os_store::KeyValueStore::default();
    let queue_store_config = product_os_store::QueueStore::default();

    // Create the crawler
    let crawler = Crawler::new(
        crawler_config,
        browser_config,
        proxy,
        &kv_store_config,
        &queue_store_config,
        vec![], // No custom actor scripts
        vec![], // No custom browser helpers
    );

    // Seed a URL to start crawling
    // This will stay within the example.com domain
    crawler.seed_url("https://example.com", &CrawlMethod::FocusCrawl);

    println!("Crawler initialized and seeded with https://example.com");
    println!("The crawler will now process URLs in the background");
}
