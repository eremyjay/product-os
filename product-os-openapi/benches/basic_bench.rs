// Benchmark for product-os-openapi
// Run with: cargo bench

use product_os_openapi::*;

fn main() {
    // Simple benchmark: parse a moderately complex OpenAPI spec
    let json = r#"{
        "openapi": "3.0.0",
        "info": {
            "title": "Benchmark API",
            "version": "1.0.0",
            "description": "A test API for benchmarking"
        },
        "paths": {
            "/users": {
                "get": {
                    "summary": "List users",
                    "operationId": "listUsers",
                    "parameters": [
                        {
                            "name": "limit",
                            "in": "query",
                            "schema": {
                                "type": "integer",
                                "minimum": 1,
                                "maximum": 100
                            }
                        }
                    ],
                    "responses": {
                        "200": {
                            "description": "Success",
                            "content": {
                                "application/json": {
                                    "schema": {
                                        "type": "array",
                                        "items": {
                                            "type": "object",
                                            "properties": {
                                                "id": {
                                                    "type": "integer"
                                                },
                                                "name": {
                                                    "type": "string"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }"#;

    // Benchmark deserialization
    let start = std::time::Instant::now();
    for _ in 0..1000 {
        let _spec: ProductOSOpenAPI = serde_json::from_str(json).unwrap();
    }
    let duration = start.elapsed();
    println!("1000 deserializations took: {:?}", duration);
    println!("Average: {:?} per deserialization", duration / 1000);

    // Benchmark serialization
    let spec: ProductOSOpenAPI = serde_json::from_str(json).unwrap();
    let start = std::time::Instant::now();
    for _ in 0..1000 {
        let _json = serde_json::to_string(&spec).unwrap();
    }
    let duration = start.elapsed();
    println!("1000 serializations took: {:?}", duration);
    println!("Average: {:?} per serialization", duration / 1000);
}
