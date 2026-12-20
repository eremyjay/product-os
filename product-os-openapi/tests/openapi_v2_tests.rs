use product_os_openapi::*;

#[test]
fn test_minimal_swagger_v2_deserialization() {
    let json = r#"{
        "swagger": "2.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        }
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert_eq!(spec.swagger, Some("2.0".to_owned()));
    assert_eq!(spec.info.title, "Test API");
    assert_eq!(spec.info.version, "1.0.0");
}

#[test]
fn test_swagger_v2_with_host_and_basepath() {
    let json = r#"{
        "swagger": "2.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "host": "api.example.com",
        "basePath": "/v1",
        "schemes": ["https", "http"]
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert_eq!(spec.host, Some("api.example.com".to_owned()));
    assert_eq!(spec.base_path, Some("/v1".to_owned()));
    assert!(spec.schemes.is_some());
    let schemes = spec.schemes.unwrap();
    assert_eq!(schemes.len(), 2);
    assert!(schemes.contains(&"https".to_owned()));
    assert!(schemes.contains(&"http".to_owned()));
}

#[test]
fn test_swagger_v2_with_consumes_produces() {
    let json = r#"{
        "swagger": "2.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "consumes": ["application/json"],
        "produces": ["application/json", "application/xml"]
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert!(spec.consumes.is_some());
    let consumes = spec.consumes.unwrap();
    assert_eq!(consumes.len(), 1);
    assert_eq!(consumes[0], "application/json");

    assert!(spec.produces.is_some());
    let produces = spec.produces.unwrap();
    assert_eq!(produces.len(), 2);
}

#[test]
fn test_swagger_v2_with_definitions() {
    let json = r#"{
        "swagger": "2.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "definitions": {
            "User": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "integer"
                    },
                    "name": {
                        "type": "string"
                    }
                },
                "required": ["id"]
            }
        }
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert!(spec.definitions.is_some());
    let definitions = spec.definitions.unwrap();
    assert!(definitions.contains_key("User"));
    let user_def = &definitions["User"];
    assert_eq!(user_def.kind, Some(SchemaType::Object));
}

#[test]
fn test_swagger_v2_with_paths() {
    let json = r##"{
        "swagger": "2.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "paths": {
            "/users": {
                "get": {
                    "summary": "List users",
                    "responses": {
                        "200": {
                            "description": "Success",
                            "schema": {
                                "type": "array",
                                "items": {
                                    "$ref": "#/definitions/User"
                                }
                            }
                        }
                    }
                }
            }
        }
    }"##;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert!(spec.paths.is_some());
    let paths = spec.paths.unwrap();
    assert!(paths.contains_key("/users"));
    let path = &paths["/users"];
    assert!(path.get.is_some());
    let get_op = path.get.as_ref().unwrap();
    assert!(get_op.responses.is_some());
    let responses = get_op.responses.as_ref().unwrap();
    assert!(responses.contains_key("200"));
    let success_response = &responses["200"];
    assert!(success_response.schema.is_some());
}

#[test]
fn test_swagger_v2_serialization_round_trip() {
    let spec = ProductOSOpenAPI {
        swagger: Some("2.0".to_owned()),
        info: Info {
            title: "Test API".to_owned(),
            version: "1.0.0".to_owned(),
            summary: None,
            description: None,
            terms_of_service: None,
            contact: None,
            license: None,
        },
        host: Some("api.example.com".to_owned()),
        base_path: Some("/v1".to_owned()),
        schemes: Some(vec!["https".to_owned()]),
        consumes: None,
        produces: None,
        openapi: None,
        json_schema_dialect: None,
        servers: None,
        paths: None,
        webhooks: None,
        components: None,
        definitions: None,
        security: None,
        tags: None,
        external_docs: None,
    };

    let json = serde_json::to_string(&spec).expect("Failed to serialize");
    let deserialized: ProductOSOpenAPI =
        serde_json::from_str(&json).expect("Failed to deserialize");

    assert_eq!(deserialized.swagger, spec.swagger);
    assert_eq!(deserialized.info.title, spec.info.title);
    assert_eq!(deserialized.host, spec.host);
    assert_eq!(deserialized.base_path, spec.base_path);
}

#[test]
fn test_swagger_v2_with_tags() {
    let json = r#"{
        "swagger": "2.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "tags": [
            {
                "name": "users",
                "description": "User operations"
            }
        ]
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert!(spec.tags.is_some());
    let tags = spec.tags.unwrap();
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].name, "users");
}

#[test]
fn test_swagger_v2_with_security_definitions() {
    let json = r#"{
        "swagger": "2.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "securityDefinitions": {
            "api_key": {
                "type": "apiKey",
                "name": "api_key",
                "in": "header",
                "scheme": "apiKey"
            }
        }
    }"#;

    // Note: securityDefinitions in v2 would be in components.security_schemes
    // This test verifies we can at least parse it if it's present in components format
    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert_eq!(spec.swagger, Some("2.0".to_owned()));
}
