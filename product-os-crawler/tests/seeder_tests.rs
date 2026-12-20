//! Tests for the Seeder module

mod common;

use product_os_crawler::CrawlMethod;

#[test]
fn test_crawl_method_from_str_focus() {
    let method = CrawlMethod::parse_crawl_method("focus");
    assert!(matches!(method, CrawlMethod::FocusCrawl));
}

#[test]
fn test_crawl_method_from_str_deep() {
    let method = CrawlMethod::parse_crawl_method("deep");
    assert!(matches!(method, CrawlMethod::DeepCrawl));
}

#[test]
fn test_crawl_method_from_str_broad_deep() {
    let method = CrawlMethod::parse_crawl_method("broad_deep");
    assert!(matches!(method, CrawlMethod::BroadDeepCrawl));
}

#[test]
fn test_crawl_method_from_str_default() {
    let method = CrawlMethod::parse_crawl_method("unknown");
    assert!(matches!(method, CrawlMethod::Ignore));
}

#[test]
fn test_crawl_method_from_str_empty() {
    let method = CrawlMethod::parse_crawl_method("");
    assert!(matches!(method, CrawlMethod::Ignore));
}
