//! Regression tests for authentication, token and nonce handling.

#[cfg(feature = "auth_verify")]
mod request_auth {
    use product_os_security::auth::*;
    use std::collections::BTreeMap;

    #[test]
    fn invalid_keys_and_empty_tags_fail_closed() {
        let query = BTreeMap::from([("role".into(), "reader".into())]);
        for key in [b"".as_slice(), &[0u8; 65]] {
            assert!(!verify_auth(b"message", b"", Some(key), None));
            assert!(!verify_auth_query(&query, false, "", Some(key)));
            assert!(!verify_auth_request::<serde_json::Value>(
                Some(&query),
                false,
                None,
                None,
                &[],
                "",
                Some(key)
            ));
        }
    }

    #[test]
    fn fields_and_domains_are_bound() {
        let key = Some(b"test-key".as_slice());
        let a = BTreeMap::from([("a".into(), "bc".into())]);
        let b = BTreeMap::from([("ab".into(), "c".into())]);
        let tag = create_auth_query(&a, false, key);
        assert!(verify_auth_query(&a, false, &tag, key));
        assert!(!verify_auth_query(&b, false, &tag, key));
        assert!(!verify_auth_headers_v2(&a, &[], &tag, key));
        let request =
            create_auth_request::<serde_json::Value>(Some(&a), false, None, None, &[], key);
        assert!(!verify_auth_request::<serde_json::Value>(
            None,
            false,
            None,
            Some(&a),
            &[],
            &request,
            key
        ));
    }

    #[test]
    fn payload_and_json_round_trip() {
        let payload = serde_json::json!({"role": "reader"});
        let key = Some(b"test-key".as_slice());
        let tag = create_auth_payload(&payload, key);
        assert!(verify_auth_payload(&payload, &tag, key));
        let tag = create_auth_json(&payload, key);
        assert!(verify_auth_json(&payload, &tag, key));
        assert!(!verify_auth_json(
            &serde_json::json!({"role": "admin"}),
            &tag,
            key
        ));
    }
}

#[cfg(feature = "jwt_auth_verify")]
mod tokens {
    use product_os_security::{DefaultClaims, JWTGenerator};

    fn generator(issuer: &str) -> JWTGenerator {
        JWTGenerator::new(None, None, issuer.into(), 3600, "api".into(), 32)
    }

    #[test]
    fn signed_identity_and_returned_id_match() {
        let mut generator = generator("issuer");
        let supplied = DefaultClaims {
            issuer: "wrong-issuer".into(),
            subject: "wrong-subject".into(),
            audience: "wrong-audience".into(),
            jwt_id: "existing-id".into(),
        };
        let expected = DefaultClaims {
            issuer: "issuer".into(),
            subject: "alice".into(),
            audience: "other-api".into(),
            jwt_id: "existing-id".into(),
        };
        let key = &[7; 32];
        let (token, id) = generator
            .jwt_auth(
                "alice".into(),
                Some("other-api".into()),
                None,
                Some(supplied),
                None,
                key,
                None,
                #[cfg(not(feature = "jwt_encrypt_decrypt_std"))]
                None,
            )
            .unwrap();
        assert_eq!(id, expected.jwt_id);
        assert!(generator
            .jwt_verify_auth(&expected, &token, key, &[], None)
            .is_err());
        let (_, actual) = generator
            .jwt_verify_auth_for_audience(&expected, &token, key, &[], None, "other-api")
            .unwrap();
        assert_eq!(actual, expected);
        assert!(super::tokens::generator("another-issuer")
            .jwt_verify_auth_for_audience(&expected, &token, key, &[], None, "other-api")
            .is_err());
    }

    #[cfg(feature = "jwt_encrypt_decrypt")]
    #[test]
    fn encrypted_token_round_trip_and_tamper_rejection() {
        let mut generator = generator("issuer");
        let claims = generator.generate_default_claims("alice".into(), None, "id".into());
        let signing = &[3; 32];
        let encryption = &[4; 32];
        let (token, id) = generator
            .jwt_auth(
                "alice".into(),
                None,
                None,
                Some(claims.clone()),
                None,
                signing,
                Some(encryption),
                #[cfg(not(feature = "jwt_encrypt_decrypt_std"))]
                None,
            )
            .unwrap();
        assert_eq!(id, claims.jwt_id);
        let nonce = [];
        assert!(generator
            .jwt_verify_auth(&claims, &token, signing, &nonce, Some(encryption))
            .is_ok());
        assert!(generator
            .jwt_verify_auth(&claims, &token, signing, &nonce, Some(&[5; 32]))
            .is_err());
        assert!(generator
            .jwt_verify_auth(&claims, "AA", signing, &nonce, Some(encryption))
            .is_err());
    }
}

#[cfg(all(
    feature = "symmetric_encrypt_decrypt",
    not(feature = "jwt_encrypt_decrypt_std")
))]
#[test]
fn nonce_generation_respects_rng_configuration() {
    let result = product_os_security::symmetric_encrypt(&[1; 32], b"message", &mut None);
    #[cfg(feature = "os-rng")]
    {
        let (ciphertext, nonce) = result.unwrap();
        assert_eq!(
            product_os_security::symmetric_decrypt(&[1; 32], &nonce, &ciphertext).unwrap(),
            b"message"
        );
    }
    #[cfg(not(feature = "os-rng"))]
    assert!(result.is_err());
}

#[cfg(feature = "hash")]
#[test]
fn legacy_hash_rejects_invalid_utf8() {
    use product_os_security::{create_hash, verify_hash};
    let algorithm = Some("paranoid_hash");
    let valid = create_hash(b"valid text", algorithm);
    assert!(verify_hash(b"valid text", &valid, None, algorithm));
    assert!(create_hash(&[0xff], algorithm).is_empty());
    assert!(!verify_hash(&[0xff], &[], None, algorithm));
    assert!(!verify_hash(&[0xff], &valid, Some(b"salt"), algorithm));
}

#[cfg(feature = "quantum_jwt")]
#[test]
fn quantum_jwt_rejects_conflicting_expiration() {
    use product_os_security::{generate_public_private_keys, get_public_key, quantum_jwt};
    let private = generate_public_private_keys().unwrap();
    let public = get_public_key(&private).unwrap();
    let claims = serde_json::json!({"sub": "alice"});
    let token = quantum_jwt::sign_with_expiration(&claims, 100, None, &private).unwrap();
    assert!(quantum_jwt::verify::<serde_json::Value>(&token, &public, None, 99).is_ok());
    assert!(quantum_jwt::verify::<serde_json::Value>(&token, &public, None, 100).is_err());
    let conflicting = serde_json::json!({"sub": "alice", "exp": 9999});
    assert!(matches!(
        quantum_jwt::sign_with_expiration(&conflicting, 100, None, &private),
        Err(quantum_jwt::QuantumJwtError::InvalidClaims)
    ));
    assert!(quantum_jwt::sign_with_expiration(&42, 100, None, &private).is_err());
}
