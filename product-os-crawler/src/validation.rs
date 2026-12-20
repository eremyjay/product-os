//! Domain validation utilities shared across crawler components.

use crate::seeder::CrawlMethod;
use product_os_browser::Request;
use url::Url;

/// Validates whether a URL is within the allowed crawl scope.
///
/// # Parameters
///
/// * `url` - The URL to validate
/// * `request` - The original request (for link chain context)
/// * `crawl_method` - The crawl strategy being used
/// * `depth` - Maximum allowed depth
/// * `breadth` - Breadth setting for Broad-Deep crawls
///
/// # Returns
///
/// `true` if the URL is valid for crawling, `false` otherwise
pub fn is_valid_crawl_domain(
    url: &Url,
    request: &Request,
    crawl_method: &CrawlMethod,
    _depth: usize,
    breadth: usize,
) -> bool {
    let url_host = match url.host() {
        Some(host) => host.to_string(),
        None => return false,
    };

    match crawl_method {
        CrawlMethod::Ignore => true,
        CrawlMethod::FocusCrawl | CrawlMethod::DeepCrawl => {
            // Must stay on the same domain as the root URL
            request.link_chain.first().is_none_or(|root_url| {
                root_url
                    .host()
                    .is_some_and(|root_host| url_host == root_host.to_string())
            })
        }
        CrawlMethod::BroadDeepCrawl => request.link_chain.first().is_none_or(|root_url| {
            root_url.host().is_some_and(|root_host| {
                let root_host_str = root_host.to_string();
                if breadth == 0 {
                    url_host == root_host_str
                } else if breadth == 1 {
                    url_host.contains(&root_host_str)
                } else {
                    true
                }
            })
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_request::Method;
    use std::collections::HashMap;

    fn make_url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn make_request(url: &str, root: Option<&str>) -> Request {
        let link_chain = if let Some(root) = root {
            vec![make_url(root)]
        } else {
            vec![]
        };

        Request {
            url: make_url(url),
            link_chain,
            method: Method::GET,
            payload: None,
            headers: HashMap::new(),
            reload: false,
        }
    }

    #[test]
    fn test_ignore_allows_all() {
        let url = make_url("https://anywhere.com");
        let request = make_request("https://example.com", Some("https://example.com"));
        assert!(is_valid_crawl_domain(
            &url,
            &request,
            &CrawlMethod::Ignore,
            5,
            0
        ));
    }

    #[test]
    fn test_focus_crawl_same_domain() {
        let url = make_url("https://example.com/page");
        let request = make_request("https://example.com", Some("https://example.com"));
        assert!(is_valid_crawl_domain(
            &url,
            &request,
            &CrawlMethod::FocusCrawl,
            5,
            0
        ));
    }

    #[test]
    fn test_focus_crawl_different_domain() {
        let url = make_url("https://other.com");
        let request = make_request("https://example.com", Some("https://example.com"));
        assert!(!is_valid_crawl_domain(
            &url,
            &request,
            &CrawlMethod::FocusCrawl,
            5,
            0
        ));
    }

    #[test]
    fn test_broad_deep_breadth_0() {
        let url = make_url("https://example.com/page");
        let request = make_request("https://example.com", Some("https://example.com"));
        assert!(is_valid_crawl_domain(
            &url,
            &request,
            &CrawlMethod::BroadDeepCrawl,
            5,
            0
        ));

        let url = make_url("https://other.com");
        assert!(!is_valid_crawl_domain(
            &url,
            &request,
            &CrawlMethod::BroadDeepCrawl,
            5,
            0
        ));
    }

    #[test]
    fn test_broad_deep_breadth_1() {
        let url = make_url("https://sub.example.com");
        let request = make_request("https://example.com", Some("https://example.com"));
        assert!(is_valid_crawl_domain(
            &url,
            &request,
            &CrawlMethod::BroadDeepCrawl,
            5,
            1
        ));
    }

    #[test]
    fn test_broad_deep_breadth_2_allows_all() {
        let url = make_url("https://anywhere.com");
        let request = make_request("https://example.com", Some("https://example.com"));
        assert!(is_valid_crawl_domain(
            &url,
            &request,
            &CrawlMethod::BroadDeepCrawl,
            5,
            2
        ));
    }
}
