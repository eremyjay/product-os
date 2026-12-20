use crate::ResponseContent;
use parking_lot::Mutex;
use product_os_request::Uri;
use product_os_store::ProductOSKeyValueStore;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
pub struct CachedContent {
    current_content: Option<Arc<ResponseContent>>,
}

impl CachedContent {
    #[allow(dead_code)]
    pub fn new(current_content: ResponseContent) -> Self {
        Self {
            current_content: Some(Arc::new(current_content)),
        }
    }

    pub fn from_arc(current_content: Arc<ResponseContent>) -> Self {
        Self {
            current_content: Some(current_content),
        }
    }

    pub fn get_content(&self) -> Option<Arc<ResponseContent>> {
        self.current_content.clone()
    }
}

#[derive(Serialize, Deserialize)]
pub struct CachedResponse {
    pub headers: HashMap<String, String>,
    pub content: Vec<u8>,
}

#[derive(Clone)]
pub struct Cache {
    cache_enabled: bool,
    cache_matcher: Regex,
    /// Maximum proxy cache entries (`0` = unlimited).
    max_entries: usize,
    /// Insertion order for eviction when the backing store cannot enumerate keys.
    cached_keys: Arc<Mutex<Vec<String>>>,

    key_value_store: Arc<ProductOSKeyValueStore>,
}

impl Cache {
    pub fn new(
        cache_enabled: bool,
        cache_matcher: Regex,
        max_entries: i32,
        key_value_store: Arc<ProductOSKeyValueStore>,
    ) -> Self {
        Self {
            cache_enabled,
            cache_matcher,
            max_entries: if max_entries > 0 {
                max_entries as usize
            } else {
                0
            },
            cached_keys: Arc::new(Mutex::new(Vec::new())),
            key_value_store,
        }
    }

    fn record_cache_key(&self, key: &str) {
        if self.max_entries == 0 {
            return;
        }
        let proxy_cache_group = "proxy_cache";
        let mut keys = self.cached_keys.lock();
        keys.retain(|existing| existing != key);
        keys.push(key.to_string());
        while keys.len() > self.max_entries {
            let Some(oldest) = keys.first().cloned() else {
                break;
            };
            keys.remove(0);
            if self
                .key_value_store
                .group_specific_remove(&oldest, proxy_cache_group)
                .is_err()
            {
            } else {
            }
        }
    }

    pub fn get_cached(&self, _request_uri: &Uri, uri_hash: String) -> Option<CachedResponse> {
        if self.cache_enabled {
            let proxy_cache_group = "proxy_cache";
            if let Ok(cached_content) = self
                .key_value_store
                .group_specific_get(uri_hash.as_str(), proxy_cache_group)
            {
                if !cached_content.is_empty() {
                    match serde_json::from_str(&cached_content) {
                        Ok(response) => {
                            return Some(response);
                        }
                        Err(_e) => {}
                    }
                }
            }
        }

        None
    }

    pub fn cache_content(
        &self,
        _response_uri: Uri,
        uri_hash: String,
        headers_map: HashMap<String, String>,
        content_body: Vec<u8>,
    ) -> bool {
        let content_type = match headers_map.get("content-type") {
            None => String::from("unknown"),
            Some(ct) => ct.to_owned(),
        };

        if self.cache_enabled && self.cache_matcher.find(content_type.as_str()).is_some() {
            let proxy_cache_group = "proxy_cache";
            match self
                .key_value_store
                .group_specific_get(uri_hash.as_str(), proxy_cache_group)
            {
                Ok(cached) if !cached.is_empty() => return true,
                Ok(_) | Err(_) => {
                    let cached_content = CachedResponse {
                        headers: headers_map,
                        content: content_body,
                    };

                    match serde_json::to_string(&cached_content) {
                        Ok(serialized) => {
                            if self
                                .key_value_store
                                .group_specific_set(
                                    uri_hash.as_str(),
                                    serialized.as_str(),
                                    proxy_cache_group,
                                )
                                .is_ok()
                            {
                                self.record_cache_key(uri_hash.as_str());
                                return true;
                            }
                        }
                        Err(_e) => {}
                    }
                }
            }
        }

        false
    }

    #[cfg(test)]
    fn cached_key_order(&self) -> Vec<String> {
        self.cached_keys.lock().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_store::KeyValueStore;

    fn create_test_cache(max_entries: i32) -> Cache {
        let store = Arc::new(ProductOSKeyValueStore::try_new(&KeyValueStore::default()).unwrap());
        let matcher = Regex::new(".*").unwrap();
        Cache::new(true, matcher, max_entries, store)
    }

    #[test]
    fn test_cached_content_new() {
        let response = ResponseContent::new_test("<html></html>");
        let cached = CachedContent::new(response.lock().clone());
        assert!(cached.get_content().is_some());
    }

    #[test]
    fn test_cached_content_default() {
        let cached = CachedContent::default();
        assert!(cached.get_content().is_none());
    }

    #[test]
    fn test_cache_new() {
        let cache = create_test_cache(0);
        // Just test that it was created successfully
        assert_eq!(cache.cache_enabled, true);
    }

    #[test]
    fn test_cached_response_serialization() {
        let mut headers = HashMap::new();
        headers.insert("content-type".to_string(), "text/html".to_string());

        let response = CachedResponse {
            headers,
            content: vec![1, 2, 3, 4],
        };

        let json = serde_json::to_string(&response).unwrap();
        let deserialized: CachedResponse = serde_json::from_str(&json).unwrap();

        assert_eq!(response.content, deserialized.content);
        assert_eq!(
            response.headers.get("content-type"),
            deserialized.headers.get("content-type")
        );
    }

    #[test]
    fn test_cache_disabled() {
        let store = Arc::new(ProductOSKeyValueStore::try_new(&KeyValueStore::default()).unwrap());
        let matcher = Regex::new(".*").unwrap();
        let cache = Cache::new(false, matcher, 0, store);

        let uri = Uri::from_static("http://test.com");
        let result = cache.get_cached(&uri, "test_hash".to_string());
        assert!(result.is_none());
    }

    #[test]
    fn cache_size_evicts_oldest_entry() {
        let cache = create_test_cache(2);
        let uri = Uri::from_static("http://test.com");
        assert!(cache.cache_content(
            uri.clone(),
            "hash1".into(),
            HashMap::from([("content-type".into(), "text/html".into())]),
            b"a".to_vec(),
        ));
        assert!(cache.cache_content(
            uri.clone(),
            "hash2".into(),
            HashMap::from([("content-type".into(), "text/html".into())]),
            b"b".to_vec(),
        ));
        assert!(cache.cache_content(
            uri,
            "hash3".into(),
            HashMap::from([("content-type".into(), "text/html".into())]),
            b"c".to_vec(),
        ));
        let keys = cache.cached_key_order();
        assert_eq!(keys.len(), 2);
        assert!(!keys.iter().any(|k| k == "hash1"));
        assert!(keys.iter().any(|k| k == "hash2"));
        assert!(keys.iter().any(|k| k == "hash3"));
    }
}
