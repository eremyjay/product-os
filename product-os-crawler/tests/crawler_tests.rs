//! Tests for the Crawler service

mod common;

// Unit tests only; full Crawler instantiation requires mocked dependencies

#[cfg(test)]
mod crawler_tests {
    use product_os_crawler::CrawlMethod;

    #[test]
    fn test_crawl_method_serialization() {
        let method = CrawlMethod::FocusCrawl;
        let serialized = serde_json::to_string(&method).unwrap();
        let deserialized: CrawlMethod = serde_json::from_str(&serialized).unwrap();
        assert!(matches!(deserialized, CrawlMethod::FocusCrawl));
    }

    #[test]
    fn test_crawl_method_debug() {
        let method = CrawlMethod::DeepCrawl;
        let debug_str = format!("{:?}", method);
        assert!(debug_str.contains("DeepCrawl"));
    }
}
