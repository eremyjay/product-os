use product_os_openapi::*;

#[test]
fn test_minimal_openapi_v3_deserialization() {
    let json = r#"{
        "openapi": "3.0.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        }
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert_eq!(spec.openapi, Some("3.0.0".to_owned()));
    assert_eq!(spec.info.title, "Test API");
    assert_eq!(spec.info.version, "1.0.0");
}

#[test]
fn test_openapi_v3_with_servers() {
    let json = r#"{
        "openapi": "3.0.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "servers": [
            {
                "url": "https://api.example.com",
                "description": "Production server"
            }
        ]
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert!(spec.servers.is_some());
    let servers = spec.servers.unwrap();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].url, "https://api.example.com");
    assert_eq!(servers[0].description, Some("Production server".to_owned()));
}

#[test]
fn test_openapi_v3_with_paths() {
    let json = r#"{
        "openapi": "3.0.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "paths": {
            "/users": {
                "get": {
                    "summary": "List users",
                    "operationId": "listUsers",
                    "responses": {
                        "200": {
                            "description": "Successful response"
                        }
                    }
                }
            }
        }
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert!(spec.paths.is_some());
    let paths = spec.paths.unwrap();
    assert!(paths.contains_key("/users"));
    let path_item = &paths["/users"];
    assert!(path_item.get.is_some());
    let get_op = path_item.get.as_ref().unwrap();
    assert_eq!(get_op.summary, Some("List users".to_owned()));
    assert_eq!(get_op.operation_id, Some("listUsers".to_owned()));
}

#[test]
fn test_openapi_v3_with_components() {
    let json = r#"{
        "openapi": "3.0.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "components": {
            "schemas": {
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
                    "required": ["id", "name"]
                }
            }
        }
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert!(spec.components.is_some());
    let components = spec.components.unwrap();
    assert!(components.schemas.is_some());
    let schemas = components.schemas.unwrap();
    assert!(schemas.contains_key("User"));
    let user_schema = &schemas["User"];
    assert_eq!(user_schema.kind, Some(SchemaType::Object));
    assert!(user_schema.properties.is_some());
    assert!(user_schema.required.is_some());
    let required = user_schema.required.as_ref().unwrap();
    assert_eq!(required.len(), 2);
    assert!(required.contains(&"id".to_owned()));
    assert!(required.contains(&"name".to_owned()));
}

#[test]
fn test_openapi_v3_with_security() {
    let json = r#"{
        "openapi": "3.0.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "components": {
            "securitySchemes": {
                "bearerAuth": {
                    "type": "http",
                    "scheme": "bearer",
                    "bearerFormat": "JWT"
                }
            }
        },
        "security": [
            {
                "bearerAuth": []
            }
        ]
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert!(spec.security.is_some());
    assert!(spec.components.is_some());
    let components = spec.components.unwrap();
    assert!(components.security_schemes.is_some());
    let schemes = components.security_schemes.unwrap();
    assert!(schemes.contains_key("bearerAuth"));
}

#[test]
fn test_openapi_v3_with_tags() {
    let json = r#"{
        "openapi": "3.0.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "tags": [
            {
                "name": "users",
                "description": "User management"
            },
            {
                "name": "products"
            }
        ]
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert!(spec.tags.is_some());
    let tags = spec.tags.unwrap();
    assert_eq!(tags.len(), 2);
    assert_eq!(tags[0].name, "users");
    assert_eq!(tags[0].description, Some("User management".to_owned()));
    assert_eq!(tags[1].name, "products");
    assert_eq!(tags[1].description, None);
}

#[test]
fn test_openapi_v3_serialization_round_trip() {
    let spec = ProductOSOpenAPI {
        openapi: Some("3.0.0".to_owned()),
        info: Info {
            title: "Test API".to_owned(),
            version: "1.0.0".to_owned(),
            summary: None,
            description: Some("A test API".to_owned()),
            terms_of_service: None,
            contact: None,
            license: None,
        },
        json_schema_dialect: None,
        servers: None,
        paths: None,
        webhooks: None,
        components: None,
        definitions: None,
        security: None,
        tags: None,
        external_docs: None,
        swagger: None,
        host: None,
        base_path: None,
        schemes: None,
        consumes: None,
        produces: None,
    };

    let json = serde_json::to_string(&spec).expect("Failed to serialize");
    let deserialized: ProductOSOpenAPI =
        serde_json::from_str(&json).expect("Failed to deserialize");

    assert_eq!(deserialized.openapi, spec.openapi);
    assert_eq!(deserialized.info.title, spec.info.title);
    assert_eq!(deserialized.info.version, spec.info.version);
    assert_eq!(deserialized.info.description, spec.info.description);
}

#[test]
fn test_openapi_v3_with_references() {
    let json = r##"{
        "openapi": "3.0.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "paths": {
            "/users": {
                "$ref": "#/components/pathItems/UserPath"
            }
        },
        "components": {
            "schemas": {
                "User": {
                    "type": "object",
                    "properties": {
                        "address": {
                            "$ref": "#/components/schemas/Address"
                        }
                    }
                },
                "Address": {
                    "type": "object",
                    "properties": {
                        "street": {
                            "type": "string"
                        }
                    }
                }
            }
        }
    }"##;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    assert!(spec.paths.is_some());
    let paths = spec.paths.unwrap();
    let user_path = &paths["/users"];
    assert_eq!(
        user_path.reference,
        Some("#/components/pathItems/UserPath".to_owned())
    );
}

#[test]
fn test_schema_with_all_of() {
    let json = r##"{
        "openapi": "3.0.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "components": {
            "schemas": {
                "Pet": {
                    "allOf": [
                        {
                            "$ref": "#/components/schemas/Animal"
                        },
                        {
                            "type": "object",
                            "properties": {
                                "name": {
                                    "type": "string"
                                }
                            }
                        }
                    ]
                }
            }
        }
    }"##;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    let components = spec.components.unwrap();
    let schemas = components.schemas.unwrap();
    let pet_schema = &schemas["Pet"];
    assert!(pet_schema.all_of.is_some());
    let all_of = pet_schema.all_of.as_ref().unwrap();
    assert_eq!(all_of.len(), 2);
}

#[test]
fn test_operation_with_parameters() {
    let json = r#"{
        "openapi": "3.0.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "paths": {
            "/users/{userId}": {
                "get": {
                    "parameters": [
                        {
                            "name": "userId",
                            "in": "path",
                            "required": true,
                            "schema": {
                                "type": "string"
                            }
                        },
                        {
                            "name": "filter",
                            "in": "query",
                            "required": false,
                            "schema": {
                                "type": "string"
                            }
                        }
                    ],
                    "responses": {
                        "200": {
                            "description": "Success"
                        }
                    }
                }
            }
        }
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    let paths = spec.paths.unwrap();
    let path = &paths["/users/{userId}"];
    let get_op = path.get.as_ref().unwrap();
    assert!(get_op.parameters.is_some());
    let params = get_op.parameters.as_ref().unwrap();
    assert_eq!(params.len(), 2);
    assert_eq!(params[0].name, Some("userId".to_owned()));
    assert_eq!(params[0].location, Some("path".to_owned()));
    assert_eq!(params[0].required, Some(true));
}

#[test]
fn test_request_body() {
    let json = r#"{
        "openapi": "3.0.0",
        "info": {
            "title": "Test API",
            "version": "1.0.0"
        },
        "paths": {
            "/users": {
                "post": {
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "properties": {
                                        "name": {
                                            "type": "string"
                                        }
                                    }
                                }
                            }
                        }
                    },
                    "responses": {
                        "201": {
                            "description": "Created"
                        }
                    }
                }
            }
        }
    }"#;

    let spec: ProductOSOpenAPI = serde_json::from_str(json).expect("Failed to deserialize");
    let paths = spec.paths.unwrap();
    let path = &paths["/users"];
    let post_op = path.post.as_ref().unwrap();
    assert!(post_op.request_body.is_some());
    let req_body = post_op.request_body.as_ref().unwrap();
    assert_eq!(req_body.required, Some(true));
    assert!(req_body.content.contains_key("application/json"));
}
