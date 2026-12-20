#![cfg(feature = "core_authentication")]

//! Tests for the setup_auth_store function and relational types

use product_os_authentication::ProductOSUser;
use product_os_store::ProductOSRelationalObject;

#[test]
fn test_user_has_relational_methods() {
    let user = ProductOSUser::default();
    let _insert = user.relational_insert();
}
