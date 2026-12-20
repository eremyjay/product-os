//! Integration tests for the Crawler public API

use product_os_capabilities::Service;
use product_os_crawler::{CrawlMethod, Crawler};

#[tokio::test]
async fn test_crawler_initialization() {
    // This test ensures that the Crawler can be instantiated with default configs
    // Actual crawling would require working store backends

    let crawler_config = product_os_crawler::config::Crawler::default();
    let browser_config = product_os_browser::Browser::default();
    let proxy = product_os_proxy::Proxy::new(product_os_proxy::NetworkProxy::default());
    let kv_config = product_os_store::KeyValueStore::default();
    let queue_config = product_os_store::QueueStore::default();

    let crawler = Crawler::new(
        crawler_config,
        browser_config,
        proxy,
        &kv_config,
        &queue_config,
        vec![],
        vec![],
    );

    // Test that basic methods don't panic
    assert!(crawler.is_enabled());
    assert!(crawler.is_active());
    assert_eq!(crawler.identifier(), "Crawler");
}

#[test]
fn test_crawl_method_all_variants() {
    // Test all crawl method string conversions
    assert!(matches!(
        CrawlMethod::parse_crawl_method("focus"),
        CrawlMethod::FocusCrawl
    ));
    assert!(matches!(
        CrawlMethod::parse_crawl_method("deep"),
        CrawlMethod::DeepCrawl
    ));
    assert!(matches!(
        CrawlMethod::parse_crawl_method("broad_deep"),
        CrawlMethod::BroadDeepCrawl
    ));
    assert!(matches!(
        CrawlMethod::parse_crawl_method(""),
        CrawlMethod::Ignore
    ));
    assert!(matches!(
        CrawlMethod::parse_crawl_method("invalid"),
        CrawlMethod::Ignore
    ));
}
