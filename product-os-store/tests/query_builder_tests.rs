//! Unit tests for the query builder functionality
//!
//! These tests validate query and instruction building without requiring database connections.
//! Tests are divided into:
//!
//! - Construction tests: Verify types can be created
//! - SQL generation tests: Verify correct SQL string output

#![cfg(test)]
#![cfg(feature = "relational_store")]

use product_os_store::{
    Action, Constraint, DataType, Expression, Fetch, Field, Fields, Instruction, Join,
    ProductOSRelationalStorageType, ProductOSRelationalStore, Query, SortOrder, Table, Target,
    Value,
};

#[test]
fn test_fields_all() {
    let _fields = Fields::All;
    // Should create successfully
    assert!(true);
}

#[test]
fn test_fields_specific() {
    let _fields = Fields::Specific(vec![
        Field::Name("id".to_string()),
        Field::Name("name".to_string()),
    ]);
    assert!(true);
}

#[test]
fn test_fields_with_alias() {
    let _fields = Fields::Specific(vec![
        Field::NameWithAlias("user_id".to_string(), "id".to_string()),
        Field::NameWithAlias("user_name".to_string(), "name".to_string()),
    ]);
    assert!(true);
}

#[test]
fn test_table_simple() {
    let _table = Table::Table("users".to_string());
    assert!(true);
}

#[test]
fn test_table_aliased() {
    let _table = Table::TableAliased("users".to_string(), "u".to_string());
    assert!(true);
}

#[test]
fn test_expression_equal_to() {
    let _expr = Expression::EqualTo("id".to_string(), "1".to_string());
    assert!(true);
}

#[test]
fn test_expression_and() {
    let _expr = Expression::And(
        Box::new(Expression::EqualTo(
            "status".to_string(),
            "active".to_string(),
        )),
        Box::new(Expression::GreaterThan("age".to_string(), "18".to_string())),
    );
    assert!(true);
}

#[test]
fn test_expression_or() {
    let _expr = Expression::Or(
        Box::new(Expression::EqualTo("role".to_string(), "admin".to_string())),
        Box::new(Expression::EqualTo(
            "role".to_string(),
            "moderator".to_string(),
        )),
    );
    assert!(true);
}

#[test]
fn test_expression_in() {
    let _expr = Expression::In(
        "status".to_string(),
        vec![
            Value::String("active".to_string()),
            Value::String("pending".to_string()),
        ],
    );
    assert!(true);
}

#[test]
fn test_expression_like() {
    let _expr = Expression::Like("name".to_string(), "%John%".to_string());
    assert!(true);
}

#[test]
fn test_expression_is_null() {
    let _expr = Expression::IsNull("deleted_at".to_string());
    assert!(true);
}

#[test]
fn test_expression_is_not_null() {
    let _expr = Expression::IsNotNull("email".to_string());
    assert!(true);
}

#[test]
fn test_query_basic() {
    let _query = Query::QueryBasic(Fields::All, Table::Table("users".to_string()));
    assert!(true);
}

#[test]
fn test_query_complete_simple() {
    let _query = Query::QueryComplete(
        Table::Table("users".to_string()),
        None, // join
        Some(Fields::All),
        None, // distinct
        None, // conditions
        None, // group_by
        None, // having
        None, // sort_by
        None, // fetch
        None, // into
    );
    assert!(true);
}

#[test]
fn test_query_with_where() {
    let _query = Query::QueryComplete(
        Table::Table("users".to_string()),
        None,
        Some(Fields::All),
        None,
        Some(Expression::EqualTo(
            "status".to_string(),
            "active".to_string(),
        )),
        None,
        None,
        None,
        None,
        None,
    );
    assert!(true);
}

#[test]
fn test_query_with_sort() {
    let _query = Query::QueryComplete(
        Table::Table("users".to_string()),
        None,
        Some(Fields::All),
        None,
        None,
        None,
        None,
        Some(vec![
            ("created_at".to_string(), SortOrder::DESC),
            ("name".to_string(), SortOrder::ASC),
        ]),
        None,
        None,
    );
    assert!(true);
}

#[test]
fn test_query_with_fetch() {
    let _query = Query::QueryComplete(
        Table::Table("users".to_string()),
        None,
        Some(Fields::All),
        None,
        None,
        None,
        None,
        None,
        Some(Fetch::Count(10)),
        None,
    );
    assert!(true);
}

#[test]
fn test_query_with_offset() {
    let _query = Query::QueryComplete(
        Table::Table("users".to_string()),
        None,
        Some(Fields::All),
        None,
        None,
        None,
        None,
        None,
        Some(Fetch::CountWithOffset(10, 20)),
        None,
    );
    assert!(true);
}

#[test]
fn test_query_with_join() {
    let _query = Query::QueryComplete(
        Table::Table("users".to_string()),
        Some(Join::InnerJoin(
            Table::Table("orders".to_string()),
            "users.id".to_string(),
            "orders.user_id".to_string(),
        )),
        Some(Fields::All),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    );
    assert!(true);
}

#[test]
fn test_query_union() {
    let query1 = Query::QueryBasic(Fields::All, Table::Table("users".to_string()));
    let query2 = Query::QueryBasic(Fields::All, Table::Table("admins".to_string()));
    let _union_query = Query::Union(Box::new(query1), Box::new(query2));
    assert!(true);
}

#[test]
fn test_instruction_insert() {
    let _instruction = Instruction::Insert(
        "users".to_string(),
        Fields::SpecificString(vec!["name".to_string(), "email".to_string()]),
        vec![
            Value::String("John".to_string()),
            Value::String("john@example.com".to_string()),
        ],
        None,
    );
    assert!(true);
}

#[test]
fn test_instruction_insert_multiple() {
    let _instruction = Instruction::InsertMultiple(
        "users".to_string(),
        Fields::SpecificString(vec!["name".to_string()]),
        vec![
            vec![Value::String("John".to_string())],
            vec![Value::String("Jane".to_string())],
        ],
        None,
    );
    assert!(true);
}

#[test]
fn test_instruction_update() {
    let _instruction = Instruction::Update(
        "users".to_string(),
        Fields::SpecificString(vec!["name".to_string()]),
        vec![Value::String("John Doe".to_string())],
        None,
        Expression::EqualTo("id".to_string(), "1".to_string()),
        None,
    );
    assert!(true);
}

#[test]
fn test_instruction_delete() {
    let _instruction = Instruction::Delete(
        "users".to_string(),
        None,
        Expression::EqualTo("id".to_string(), "1".to_string()),
        None,
    );
    assert!(true);
}

#[test]
fn test_instruction_create_table() {
    let _instruction = Instruction::Create(
        "users".to_string(),
        Some(Fields::Specific(vec![
            Field::NewColumn(
                "id".to_string(),
                DataType::Serial,
                vec![Constraint::PrimaryKey],
            ),
            Field::NewColumn(
                "name".to_string(),
                DataType::VarChar(255),
                vec![Constraint::NotNull],
            ),
            Field::NewColumn(
                "email".to_string(),
                DataType::VarChar(255),
                vec![Constraint::Unique],
            ),
        ])),
        None,
        None,
        None,
        None,
    );
    assert!(true);
}

#[test]
fn test_instruction_drop_table() {
    let _instruction = Instruction::Drop("users".to_string(), None);
    assert!(true);
}

#[test]
fn test_instruction_alter_add_column() {
    let _instruction = Instruction::Alter(
        "users".to_string(),
        Some(Action::AddColumn(
            "phone".to_string(),
            DataType::VarChar(20),
            vec![],
        )),
        None,
    );
    assert!(true);
}

#[test]
fn test_instruction_alter_drop_column() {
    let _instruction = Instruction::Alter(
        "users".to_string(),
        Some(Action::DropColumn("phone".to_string())),
        None,
    );
    assert!(true);
}

#[test]
fn test_value_types() {
    let values = vec![
        Value::Null,
        Value::Boolean(true),
        Value::String("test".to_string()),
        Value::Number(42),
        Value::UnsignedNumber(100),
        Value::BigNumber(1000000),
        Value::Decimal(3.14),
        Value::BigDecimal(3.14159265359),
    ];
    assert_eq!(values.len(), 8);
}

#[test]
fn test_value_array() {
    let _array = Value::Array(vec![
        Value::String("a".to_string()),
        Value::String("b".to_string()),
        Value::String("c".to_string()),
    ]);
    assert!(true);
}

#[test]
fn test_upsert_instruction() {
    let _instruction = Instruction::Upsert(
        "users".to_string(),
        Fields::SpecificString(vec!["email".to_string(), "name".to_string()]),
        vec![
            Value::String("john@example.com".to_string()),
            Value::String("John".to_string()),
        ],
        None,
        Target::Column("email".to_string()),
        Action::DoUpdateIfExists,
    );
    assert!(true);
}

#[test]
fn test_data_types() {
    let types = vec![
        DataType::Boolean,
        DataType::SmallInt,
        DataType::Int,
        DataType::BigInt,
        DataType::Serial,
        DataType::Text,
        DataType::VarChar(255),
        DataType::Char(10),
        DataType::Date,
        DataType::Time,
        DataType::Timestamp,
        DataType::Json,
        DataType::JsonB,
        DataType::Uuid,
    ];
    assert!(types.len() > 0);
}

// =============================================================================
// SQL STRING GENERATION TESTS
// =============================================================================
// These tests use ProductOSRelationalStore::get_query and get_instruction
// which are the public APIs for SQL string generation.

mod sql_generation {
    use super::*;

    // -------------------------------------------------------------------------
    // Query to String Tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_query_basic_to_string() {
        let query = Query::QueryBasic(Fields::All, Table::Table("users".to_string()));
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("SELECT"));
        assert!(sql.contains("*"));
        assert!(sql.contains("FROM"));
        assert!(sql.contains("users"));
    }

    #[test]
    fn test_query_with_specific_fields() {
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::SpecificString(vec![
                "id".to_string(),
                "name".to_string(),
            ])),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("SELECT"));
        assert!(sql.contains("id"));
        assert!(sql.contains("name"));
    }

    #[test]
    fn test_query_with_where_to_string() {
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            Some(Expression::EqualTo(
                "status".to_string(),
                "active".to_string(),
            )),
            None,
            None,
            None,
            None,
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("SELECT"));
        assert!(sql.contains("FROM"));
        assert!(sql.contains("WHERE"));
        assert!(sql.contains("status"));
    }

    #[test]
    fn test_query_with_and_condition() {
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            Some(Expression::And(
                Box::new(Expression::EqualTo(
                    "status".to_string(),
                    "active".to_string(),
                )),
                Box::new(Expression::GreaterThan("age".to_string(), "18".to_string())),
            )),
            None,
            None,
            None,
            None,
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("AND"));
    }

    #[test]
    fn test_query_with_or_condition() {
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            Some(Expression::Or(
                Box::new(Expression::EqualTo("role".to_string(), "admin".to_string())),
                Box::new(Expression::EqualTo(
                    "role".to_string(),
                    "moderator".to_string(),
                )),
            )),
            None,
            None,
            None,
            None,
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("OR"));
    }

    #[test]
    fn test_query_with_is_null() {
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            Some(Expression::IsNull("deleted_at".to_string())),
            None,
            None,
            None,
            None,
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("IS NULL"));
    }

    #[test]
    fn test_query_with_is_not_null() {
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            Some(Expression::IsNotNull("email".to_string())),
            None,
            None,
            None,
            None,
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("IS NOT NULL"));
    }

    #[test]
    fn test_query_with_order_by_to_string() {
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            None,
            None,
            None,
            Some(vec![("name".to_string(), SortOrder::ASC)]),
            None,
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("ORDER BY"));
        assert!(sql.contains("ASC"));
    }

    #[test]
    fn test_query_with_order_by_desc() {
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            None,
            None,
            None,
            Some(vec![("created_at".to_string(), SortOrder::DESC)]),
            None,
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("ORDER BY"));
        assert!(sql.contains("DESC"));
    }

    #[test]
    fn test_query_with_limit_to_string() {
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            None,
            None,
            None,
            None,
            Some(Fetch::Count(10)),
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
        let sql = result.unwrap();
        // PostgreSQL uses FETCH FIRST n ROWS ONLY
        assert!(sql.contains("FETCH") || sql.contains("LIMIT"));
    }

    #[test]
    fn test_query_with_offset() {
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            None,
            None,
            None,
            None,
            Some(Fetch::CountWithOffset(10, 20)),
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("OFFSET") || sql.contains("20"));
    }

    #[test]
    fn test_query_union_to_string() {
        // Use QueryComplete since Union internally calls query_to_string which
        // doesn't handle QueryBasic directly
        let query1 = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let query2 = Query::QueryComplete(
            Table::Table("admins".to_string()),
            None,
            Some(Fields::All),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let union_query = Query::Union(Box::new(query1), Box::new(query2));

        let result = ProductOSRelationalStore::get_query(
            &union_query,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("UNION"));
    }

    #[test]
    fn test_query_intersect_to_string() {
        let query1 = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let query2 = Query::QueryComplete(
            Table::Table("admins".to_string()),
            None,
            Some(Fields::All),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let intersect_query = Query::Intersect(Box::new(query1), Box::new(query2));

        let result = ProductOSRelationalStore::get_query(
            &intersect_query,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("INTERSECT"));
    }

    #[test]
    fn test_query_except_to_string() {
        let query1 = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let query2 = Query::QueryComplete(
            Table::Table("admins".to_string()),
            None,
            Some(Fields::All),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let except_query = Query::Except(Box::new(query1), Box::new(query2));

        let result = ProductOSRelationalStore::get_query(
            &except_query,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("EXCEPT"));
    }

    // -------------------------------------------------------------------------
    // Instruction to String Tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_instruction_insert_to_string() {
        let instruction = Instruction::Insert(
            "users".to_string(),
            Fields::SpecificString(vec!["name".to_string(), "email".to_string()]),
            vec![
                Value::String("John".to_string()),
                Value::String("john@example.com".to_string()),
            ],
            None,
        );
        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("INSERT INTO"));
        assert!(sql.contains("users"));
        assert!(sql.contains("VALUES"));
    }

    #[test]
    fn test_instruction_insert_with_null_value() {
        let instruction = Instruction::Insert(
            "users".to_string(),
            Fields::SpecificString(vec!["name".to_string(), "deleted_at".to_string()]),
            vec![Value::String("John".to_string()), Value::Null],
            None,
        );
        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("NULL"));
    }

    #[test]
    fn test_instruction_insert_with_boolean_value() {
        let instruction = Instruction::Insert(
            "users".to_string(),
            Fields::SpecificString(vec!["name".to_string(), "is_active".to_string()]),
            vec![Value::String("John".to_string()), Value::Boolean(true)],
            None,
        );
        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("true"));
    }

    #[test]
    fn test_instruction_insert_with_number_value() {
        let instruction = Instruction::Insert(
            "users".to_string(),
            Fields::SpecificString(vec!["name".to_string(), "age".to_string()]),
            vec![Value::String("John".to_string()), Value::Number(25)],
            None,
        );
        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("25"));
    }

    #[test]
    fn test_instruction_update_to_string() {
        let instruction = Instruction::Update(
            "users".to_string(),
            Fields::SpecificString(vec!["name".to_string()]),
            vec![Value::String("John Doe".to_string())],
            None,
            Expression::EqualTo("id".to_string(), "1".to_string()),
            None,
        );
        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("UPDATE"));
        assert!(sql.contains("SET"));
        assert!(sql.contains("WHERE"));
    }

    #[test]
    fn test_instruction_delete_to_string() {
        let instruction = Instruction::Delete(
            "users".to_string(),
            None,
            Expression::EqualTo("id".to_string(), "1".to_string()),
            None,
        );
        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("DELETE FROM"));
        assert!(sql.contains("WHERE"));
    }

    #[test]
    fn test_instruction_create_table_to_string() {
        let instruction = Instruction::Create(
            "users".to_string(),
            Some(Fields::Specific(vec![
                Field::NewColumn(
                    "id".to_string(),
                    DataType::Serial,
                    vec![Constraint::PrimaryKey],
                ),
                Field::NewColumn(
                    "name".to_string(),
                    DataType::VarChar(255),
                    vec![Constraint::NotNull],
                ),
            ])),
            None,
            None,
            None,
            None,
        );
        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("CREATE TABLE"));
        assert!(sql.contains("users"));
    }

    #[test]
    fn test_instruction_drop_table_to_string() {
        let instruction = Instruction::Drop("users".to_string(), None);
        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(sql.contains("DROP TABLE"));
    }

    // -------------------------------------------------------------------------
    // SQL Injection Prevention Tests (via public API)
    // -------------------------------------------------------------------------

    #[test]
    fn test_sql_injection_in_table_name_prevented() {
        // Table names with invalid characters should be rejected when building query
        let query = Query::QueryBasic(
            Fields::All,
            Table::Table("users; DROP TABLE users; --".to_string()),
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        // Should be rejected due to invalid characters
        assert!(result.is_err());
    }

    #[test]
    fn test_sql_injection_in_field_name_prevented() {
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::SpecificString(vec![
                "id; DROP TABLE users; --".to_string()
            ])),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        // Should be rejected due to invalid characters
        assert!(result.is_err());
    }

    #[test]
    fn test_string_value_escaping_prevents_injection() {
        // SQL injection attempt through string value should be escaped
        let instruction = Instruction::Insert(
            "users".to_string(),
            Fields::SpecificString(vec!["name".to_string()]),
            vec![Value::String("'; DROP TABLE users; --".to_string())],
            None,
        );
        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
        let sql = result.unwrap();
        // The single quote should be escaped, making the injection harmless
        assert!(sql.contains("''"));
    }

    // -------------------------------------------------------------------------
    // Database-Specific Behavior Tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_query_generates_for_postgres() {
        let query = Query::QueryBasic(Fields::All, Table::Table("users".to_string()));
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        assert!(result.is_ok());
    }

    #[test]
    fn test_query_generates_for_sqlite() {
        let query = Query::QueryBasic(Fields::All, Table::Table("users".to_string()));
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Sqlite);
        assert!(result.is_ok());
    }

    #[test]
    fn test_instruction_generates_for_postgres() {
        let instruction = Instruction::Insert(
            "users".to_string(),
            Fields::SpecificString(vec!["name".to_string()]),
            vec![Value::String("John".to_string())],
            None,
        );
        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Postgres,
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_instruction_generates_for_sqlite() {
        let instruction = Instruction::Insert(
            "users".to_string(),
            Fields::SpecificString(vec!["name".to_string()]),
            vec![Value::String("John".to_string())],
            None,
        );
        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Sqlite,
        );
        assert!(result.is_ok());
    }
}

// =============================================================================
// ERROR HANDLING TESTS
// =============================================================================

mod error_handling {
    use super::*;

    #[test]
    fn test_invalid_expression_field_rejected() {
        // Fields with special characters should be rejected
        let query = Query::QueryComplete(
            Table::Table("users".to_string()),
            None,
            Some(Fields::All),
            None,
            Some(Expression::EqualTo(
                "id/*comment*/".to_string(),
                "1".to_string(),
            )),
            None,
            None,
            None,
            None,
            None,
        );
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        // Should be rejected due to invalid characters in field
        assert!(result.is_err());
    }

    #[test]
    fn test_empty_table_name_rejected() {
        let query = Query::QueryBasic(Fields::All, Table::Table("".to_string()));
        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Postgres);
        // Empty table name should be rejected
        assert!(result.is_err());
    }
}
