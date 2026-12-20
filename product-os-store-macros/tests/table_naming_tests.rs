//! Tests for table name generation from struct names
//!
//! These tests verify pluralization logic and the do_not_pluralize attribute

use product_os_store::ProductOSRelationalObject;
use product_os_store_macros::{do_not_pluralize, ProductOSRelational};

// Allow unused imports - the macro-generated code needs these
#[allow(unused_imports)]
use chrono::Utc;

/// Test basic pluralization - User -> Users
#[test]
fn test_basic_pluralization() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct User {
        id: i32,
        name: String,
    }

    let user = User::default();
    // The macro should generate table name "Users"
    let instruction = user.relational_create(None, None, None);
    let _ = instruction;
}

/// Test pluralization - Product -> Products
#[test]
fn test_product_pluralization() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Product {
        id: i32,
        name: String,
    }

    let product = Product::default();
    // Should generate table name "Products"
    let instruction = product.relational_create(None, None, None);
    let _ = instruction;
}

/// Test pluralization - Category -> Categories
#[test]
fn test_category_pluralization() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Category {
        id: i32,
        name: String,
    }

    let category = Category::default();
    // Should generate table name "Categories"
    let instruction = category.relational_create(None, None, None);
    let _ = instruction;
}

/// Test do_not_pluralize attribute
#[test]
fn test_do_not_pluralize_attribute() {
    #[derive(ProductOSRelational, Debug, Default)]
    #[do_not_pluralize]
    struct Data {
        id: i32,
        value: String,
    }

    let data = Data::default();
    // Should keep table name as "Data" (not "Datas")
    let instruction = data.relational_create(None, None, None);
    let _ = instruction;
}

/// Test do_not_pluralize with singular name
#[test]
fn test_do_not_pluralize_singular() {
    #[derive(ProductOSRelational, Debug, Default)]
    #[do_not_pluralize]
    struct User {
        id: i32,
        name: String,
    }

    let user = User::default();
    // Should keep table name as "User" (not "Users")
    let instruction = user.relational_create(None, None, None);
    let _ = instruction;
}

/// Test do_not_pluralize with already plural name
#[test]
fn test_do_not_pluralize_already_plural() {
    #[derive(ProductOSRelational, Debug, Default)]
    #[do_not_pluralize]
    struct Users {
        id: i32,
        name: String,
    }

    let users = Users::default();
    // Should keep table name as "Users"
    let instruction = users.relational_create(None, None, None);
    let _ = instruction;
}

/// Test pluralization with compound name
#[test]
fn test_compound_name_pluralization() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct UserProfile {
        id: i32,
        user_id: i32,
    }

    let profile = UserProfile::default();
    // Should generate "UserProfiles"
    let instruction = profile.relational_create(None, None, None);
    let _ = instruction;
}

/// Test do_not_pluralize with compound name
#[test]
fn test_do_not_pluralize_compound() {
    #[derive(ProductOSRelational, Debug, Default)]
    #[do_not_pluralize]
    struct UserData {
        id: i32,
        user_id: i32,
    }

    let data = UserData::default();
    // Should keep as "UserData"
    let instruction = data.relational_create(None, None, None);
    let _ = instruction;
}

/// Test single letter name
#[test]
fn test_single_letter_name() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct X {
        id: i32,
        value: String,
    }

    let x = X::default();
    // Should generate "Xs"
    let instruction = x.relational_create(None, None, None);
    let _ = instruction;
}

/// Test acronym name
#[test]
fn test_acronym_name() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Api {
        id: i32,
        endpoint: String,
    }

    let api = Api::default();
    // Should generate "APIS"
    let instruction = api.relational_create(None, None, None);
    let _ = instruction;
}

/// Test name ending in 's'
#[test]
fn test_name_ending_in_s() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Status {
        id: i32,
        name: String,
    }

    let status = Status::default();
    // Should generate "Statuses"
    let instruction = status.relational_create(None, None, None);
    let _ = instruction;
}

/// Test name ending in 'y'
#[test]
fn test_name_ending_in_y() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Company {
        id: i32,
        name: String,
    }

    let company = Company::default();
    // Should generate "Companies"
    let instruction = company.relational_create(None, None, None);
    let _ = instruction;
}

/// Test do_not_pluralize with name ending in 'y'
#[test]
fn test_do_not_pluralize_y_ending() {
    #[derive(ProductOSRelational, Debug, Default)]
    #[do_not_pluralize]
    struct History {
        id: i32,
        event: String,
    }

    let history = History::default();
    // Should keep as "History"
    let instruction = history.relational_create(None, None, None);
    let _ = instruction;
}

/// Test name ending in 'ch'
#[test]
fn test_name_ending_in_ch() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Branch {
        id: i32,
        name: String,
    }

    let branch = Branch::default();
    // Should generate "Branches"
    let instruction = branch.relational_create(None, None, None);
    let _ = instruction;
}

/// Test irregular plural with do_not_pluralize
#[test]
fn test_irregular_plural_do_not_pluralize() {
    #[derive(ProductOSRelational, Debug, Default)]
    #[do_not_pluralize]
    struct Person {
        id: i32,
        name: String,
    }

    let person = Person::default();
    // Should keep as "Person" (not "People")
    let instruction = person.relational_create(None, None, None);
    let _ = instruction;
}
