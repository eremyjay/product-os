#![cfg(all(feature = "form", feature = "std_hyper"))]

mod support;

use product_os_http_body::BodyBytes;
use product_os_request::{Method, ProductOSClient, ProductOSRequester};
use serde::{Serialize, Serializer};
use support::HttpFixture;

struct FailingForm;

impl Serialize for FailingForm {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom(
            "deliberate serialization failure",
        ))
    }
}

#[derive(Serialize)]
struct LoginForm<'a> {
    user: &'a str,
    password: &'a str,
}

async fn exercise<C: ProductOSClient<BodyBytes, BodyBytes>>(client: &C) {
    let server = HttpFixture::new();
    let mut structured = client.new_request(Method::POST, &server.url("/structured"));
    structured.add_header("Content-Type", "text/plain", false);
    structured
        .try_set_form(&[
            ("name", "hello world"),
            ("name", "café"),
            ("empty", ""),
            ("reserved", "&=+/?"),
        ])
        .unwrap();
    client.request(structured).await.unwrap();

    let mut encoded = client.new_request(Method::POST, &server.url("/encoded"));
    client
        .set_body_form(&mut encoded, "x=a+b&x=%2F&empty=")
        .await;
    client.request(encoded).await.unwrap();

    let mut login = client.new_request(Method::POST, &server.url("/login"));
    login
        .try_set_form(&LoginForm {
            user: "a b",
            password: "x&y",
        })
        .unwrap();
    client.request(login).await.unwrap();

    let mut unchanged = client.new_request(Method::POST, &server.url("/failure"));
    unchanged.set_form_encoded("original=%2F");
    let error = unchanged.try_set_form(&FailingForm).unwrap_err();
    assert!(error
        .to_string()
        .contains("deliberate serialization failure"));
    assert!(unchanged.try_set_form("unsupported scalar").is_err());
    client.request(unchanged).await.unwrap();

    let records = server.requests();
    assert_eq!(
        records[0].body,
        b"name=hello+world&name=caf%C3%A9&empty=&reserved=%26%3D%2B%2F%3F"
    );
    assert_eq!(records[1].body, b"x=a+b&x=%2F&empty=");
    assert_eq!(records[2].body, b"user=a+b&password=x%26y");
    assert_eq!(records[3].body, b"original=%2F");
    for record in records {
        let types: Vec<_> = record
            .headers
            .iter()
            .filter(|(name, _)| name == "content-type")
            .map(|(_, value)| value.as_str())
            .collect();
        assert_eq!(types, ["application/x-www-form-urlencoded"]);
    }
}

fn config() -> ProductOSRequester {
    let mut config = ProductOSRequester::new();
    config.force_secure(false);
    config.set_timeout(5000);
    config
}

#[cfg(feature = "std_hyper")]
#[tokio::test]
async fn hyper_form_encoding() {
    let mut client = product_os_request::ProductOSHyperClient::new();
    client.try_build(&config()).unwrap();
    exercise(&client).await;
}
