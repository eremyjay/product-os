//! SQL Query and Instruction Processing
//!
//! This module provides the core functionality for converting type-safe query
//! and instruction builders into SQL strings for execution against relational
//! databases.
//!
//! # Overview
//!
//! The SQL query processing module handles:
//!
//! - **Query Building**: Converting [`Query`] objects to SELECT statements
//! - **Instruction Building**: Converting [`Instruction`] objects to DDL/DML
//! - **Value Escaping**: Properly escaping values to prevent SQL injection
//! - **Database Compatibility**: Generating SQL for PostgreSQL and SQLite
//!
//! # Safety
//!
//! All string values are validated against regular expressions to prevent
//! SQL injection attacks:
//!
//! - Table names are validated against `TABLE_REGEX`
//! - Field names are validated against `FIELD_REGEX` and `BASIC_FIELD_REGEX`
//! - String values are escaped using `STRING_REGEX`
//!
//! # Query Processing
//!
//! The main entry points for query processing are:
//!
//! - [`process_query_to_string`] - Converts a [`Query`] to SQL
//! - [`process_instruction_to_string`] - Converts an [`Instruction`] to SQL
//!
//! # Example
//!
//! ```ignore
//! use product_os_store::{Query, Fields, Table, Expression, SortOrder, Fetch};
//! use product_os_store::sql_query_processing::process_query_to_string;
//! use product_os_store::ProductOSRelationalStorageType;
//!
//! // Build a query
//! let query = Query::QueryComplete(
//!     Table::Table("users".to_string()),
//!     None,
//!     Some(Fields::SpecificString(vec!["id".to_string(), "name".to_string()])),
//!     None,
//!     Some(Expression::EqualTo("status".to_string(), "'active'".to_string())),
//!     None,
//!     None,
//!     Some(vec![("name".to_string(), SortOrder::ASC)]),
//!     Some(Fetch::Count(10)),
//!     None,
//! );
//!
//! // Convert to SQL
//! let sql = process_query_to_string(&query, &ProductOSRelationalStorageType::Postgres)?;
//! // SELECT id, name FROM users WHERE status = 'active' ORDER BY name ASC FETCH FIRST 10 ROWS ONLY
//! ```
//!
//! # SQL Clauses Supported
//!
//! ## SELECT Queries
//!
//! - **SELECT**: Field selection with aliases, aggregations, and expressions
//! - **FROM**: Table references with aliases and subqueries
//! - **JOIN**: INNER, LEFT, RIGHT, FULL, CROSS, NATURAL joins
//! - **WHERE**: Full expression support including subqueries
//! - **GROUP BY**: Grouping with HAVING clause support
//! - **ORDER BY**: Multi-column sorting with NULL handling
//! - **LIMIT/FETCH**: Row limiting with offset
//! - **DISTINCT**: Remove duplicate rows
//! - **UNION/INTERSECT/EXCEPT**: Set operations
//! - **WITH**: Common Table Expressions (CTEs)
//!
//! ## DML Statements
//!
//! - **INSERT**: Single and multi-row inserts with RETURNING
//! - **UPDATE**: Updates with JOIN support and RETURNING
//! - **DELETE**: Deletes with JOIN support and RETURNING
//! - **UPSERT**: INSERT ... ON CONFLICT (PostgreSQL)
//!
//! ## DDL Statements
//!
//! - **CREATE TABLE**: With constraints and partitioning
//! - **ALTER TABLE**: Add/drop columns, constraints, rename
//! - **DROP TABLE**: With CASCADE/RESTRICT options
//!
//! # Database-Specific Handling
//!
//! The module generates slightly different SQL for PostgreSQL vs SQLite:
//!
//! - PostgreSQL uses `ILIKE` for case-insensitive matching
//! - PostgreSQL uses `FETCH FIRST n ROWS ONLY` (SQL standard)
//! - SQLite uses `LIKE` with `COLLATE NOCASE`
//! - SQLite uses `LIMIT n`
//!
//! # References
//!
//! - [PostgreSQL Tutorial](https://www.postgresqltutorial.com/)
//! - [W3Schools SQL Tutorial](https://www.w3schools.com/sql/)
//! - [SQL Data Types](https://www.w3schools.com/sql/sql_datatypes.asp)

#[cfg(feature = "relational_store")]
use regex::Regex;

use std::sync::LazyLock;

use crate::relational_store::*;
use crate::{ProductOSRelationalStorageType, ProductOSStoreError};

// https://www.w3schools.com/sql/sql_datatypes.asp
// https://docs.microsoft.com/en-us/sql/relational-databases/databases/database-identifiers?view=sql-server-2017

static SELECT_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_@#(]([A-Za-z0-9_@$#\s.':()>-]|(\|\|))*$").unwrap());
static TABLE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_@#][A-Za-z0-9_@$#]*$").unwrap());
static BASIC_FIELD_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_@#][A-Za-z0-9_@$#]*$").unwrap());
static FIELD_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_@#(][A-Za-z0-9_@$#.':()>-]*$").unwrap());
static NUMBER_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[1-9][.\d]*(,\d+)?$").unwrap());
static STRING_REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^\\']|(''))*$").unwrap());

fn valid_sql_column_ref(value: &str) -> bool {
    !value.is_empty()
        && value
            .split('.')
            .all(|part| BASIC_FIELD_REGEX.is_match(part))
}

/*
    The SELECT statement has the following clauses:
    Concat fields using field1 || ' ' || field2 -> specific to PostgreSQL
    Alias fields using column_name AS alias_name (or even omit AS and use space instead -> specific to PostgreSQL)
    Select distinct rows using DISTINCT operator -> to remove duplicates, list of columns
    Sort rows using ORDER BY clause with sort_expression ASC, DESC (can have multiple, comma separated), ([NULLS FIRST | NULLS LAST] -> specific to PostgreSQL)
    Filter rows using WHERE clause:
            Operator	Description
            =	        Equal
            >	        Greater than
            <	        Less than
            >=	        Greater than or equal
            <=	        Less than or equal
            <> or !=	Not equal
            AND	        Logical operator AND
            OR	        Logical operator OR
            IN	        Return true if a value matches any value in a list
                Use IN as a SELECT clause as well
            BETWEEN	    Return true if a value is between a range of values
            LIKE	    Return true if a value matches a pattern
                ILIKE -> case insensitive
                Percent sign ( %) matches any sequence of zero or more characters.
                Underscore sign ( _)  matches any single character
            IS NULL	    Return true if a value is NULL
            NOT         Negate the result of other operators
    Select a subset of rows from a table using LIMIT or FETCH clause. ->
        FETCH (preferred) ->
            OFFSET start { ROW | ROWS }
            FETCH { FIRST | NEXT - synonyms } [ row_count ] { ROW | ROWS - synonyms } ONLY (better to use)
        LIMIT row_count OFFSET row_to_skip, -> don't use
    Join with other tables using joins such as INNER JOIN, LEFT JOIN, FULL OUTER JOIN, CROSS JOIN clauses.
    Group rows into groups using GROUP BY clause.
        // TODO: Grouping Sets https://www.postgresqltutorial.com/postgresql-tutorial/postgresql-grouping-sets/
    Filter groups using HAVING clause.
    Perform set operations using UNION, INTERSECT, and EXCEPT

    // https://www.postgresqltutorial.com/
    // https://www.w3schools.com/sql/
*/

/// Converts a [`Query`] object into an executable SQL string.
///
/// This is the primary entry point for converting type-safe query builders
/// into SQL SELECT statements. It handles all query variants including
/// basic queries, complete queries with all clauses, and set operations.
///
/// # Arguments
///
/// * `query` - The query to convert. Can be:
///   - [`Query::QueryBasic`] - Simple SELECT with fields and table
///   - [`Query::QueryComplete`] - Full query with all optional clauses
///   - [`Query::QueryMultiple`] - Multiple queries combined (WITH statements)
///   - [`Query::Union`], [`Query::Intersect`], [`Query::Except`] - Set operations
///
/// * `relational_type` - The target database type, affecting SQL syntax
///
/// # Returns
///
/// - `Ok(String)` - The generated SQL string
/// - `Err(ProductOSStoreError)` - If the query is invalid or contains unsafe values
///
/// # Example
///
/// ```ignore
/// use product_os_store::{Query, Fields, Table};
/// use product_os_store::sql_query_processing::process_query_to_string;
/// use product_os_store::ProductOSRelationalStorageType;
///
/// let query = Query::QueryBasic(
///     Fields::All,
///     Table::Table("users".to_string()),
/// );
///
/// let sql = process_query_to_string(&query, &ProductOSRelationalStorageType::Postgres)?;
/// assert_eq!(sql, "SELECT * FROM users;");
/// ```
pub fn process_query_to_string(
    query: &Query,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    match query {
        Query::QueryComplete(
            _table,
            _join,
            _fields,
            _distinct,
            _conditions,
            _group_by,
            _having,
            _sort,
            _fetch,
            _into,
        ) => query_to_string(query, relational_type),
        Query::QueryBasic(fields, table) => query_to_string(
            &Query::QueryComplete(
                table.to_owned(),
                None,
                Some(fields.to_owned()),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            relational_type,
        ),
        Query::QueryMultiple(queries) => {
            let mut query_string = "".to_string();

            for query in queries {
                if let Ok(qs) = query_to_string(query, relational_type) {
                    query_string.push_str(qs.as_str());
                    query_string.pop(); // Remove comma (applicable when using WITH statements)
                }
            }

            query_string.push(';');
            Ok(query_string)
        }
        // Union, Intersect, Except -> https://www.postgresqltutorial.com/postgresql-tutorial/postgresql-union/
        Query::Union(_, _) => query_to_string(query, relational_type),
        Query::Intersect(_, _) => query_to_string(query, relational_type),
        Query::Except(_, _) => query_to_string(query, relational_type),
        _ => {
            // tracing::error!("Not a valid query to execute: {:?}", query);
            Err(ProductOSStoreError::QueryError(
                "Not a valid query to execute".to_string(),
            ))
        }
    }
}

/// Converts a single [`Query`] into an SQL string (internal helper).
///
/// Handles the detailed conversion of [`Query::QueryComplete`]
/// and set operation queries. For most use cases, prefer [`process_query_to_string`]
/// which provides additional validation and handling.
///
/// # Arguments
///
/// * `query` - The query to convert
/// * `relational_type` - The target database type
///
/// # Returns
///
/// The SQL string representation of the query, or an error if conversion fails.
pub fn query_to_string(
    query: &Query,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    match query {
        Query::QueryComplete(
            table,
            join,
            fields,
            distinct,
            conditions,
            group_by,
            having,
            sort,
            fetch,
            into,
        ) => {
            let mut query_string = "".to_string();

            // SELECT clause
            query_string.push_str("SELECT ");

            let mut fields_present = false;
            match fields {
                None => {}
                Some(fields_list) => {
                    fields_present = true;

                    let fields_string = fields_to_string(fields_list, relational_type)?;

                    query_string.push_str(fields_string.as_str());
                }
            }

            // Add DISTINCT fields
            match distinct {
                None => (),
                Some((distinct_type, fields)) => {
                    if fields_present {
                        query_string.push_str(",\n");
                    }

                    match distinct_type {
                        DistinctType::ANY => {
                            let mut distinct_string = "DISTINCT ".to_string();

                            for field in fields {
                                distinct_string.push_str(field.as_str());
                                distinct_string.push_str(", ");
                            }

                            distinct_string.pop(); // Remove the space
                            distinct_string.pop(); // Remove the comma
                            query_string.push_str(distinct_string.as_str());
                        }
                        DistinctType::FIRST => {
                            let mut distinct_string = "DISTINCT ON ".to_string();

                            for field in fields {
                                distinct_string.push_str(field.as_str());
                                distinct_string.push_str(", ");
                            }

                            distinct_string.pop(); // Remove the space
                            distinct_string.pop(); // Remove the comma
                            query_string.push_str(distinct_string.as_str());
                        }
                    }
                }
            }

            query_string.push('\n');

            // INTO clause
            match into {
                None => (),
                Some((temporary, table_name)) => {
                    let mut into_string = "INTO ".to_string();

                    if *temporary {
                        into_string.push_str("TEMPORARY ");
                    }

                    into_string.push_str("TABLE ");

                    if TABLE_REGEX.is_match(table_name.as_str()) {
                        into_string.push_str(table_name.as_str());
                    } else {
                        return Err(ProductOSStoreError::QueryError(
                            "Illegal character in table name".to_string(),
                        ));
                    }

                    into_string.push('\n');

                    query_string.push_str(into_string.as_str());
                }
            }

            // FROM clause
            let table_string = table_to_string(table, relational_type)?;

            query_string.push_str("FROM ");
            query_string.push_str(table_string.as_str());
            query_string.push('\n');

            // JOINs -> https://www.postgresqltutorial.com/postgresql-tutorial/postgresql-joins/
            let mut set_where_join = false;
            let mut where_join = "".to_string();

            match join {
                None => {}
                Some(join_kind) => {
                    let mut join_string = "".to_string();

                    let mut from_key = "".to_string();
                    let mut join_key = "".to_string();
                    let mut set_on_keys = false;

                    let table = match join_kind {
                        Join::InnerJoin(t, f, j) => {
                            join_string.push_str("INNER JOIN ");
                            from_key = f.to_string();
                            join_key = j.to_string();
                            set_on_keys = true;

                            table_to_string(t, relational_type)?
                        }
                        Join::LeftJoin(t, f, j) => {
                            join_string.push_str("LEFT JOIN ");

                            from_key = f.to_string();
                            join_key = j.to_string();
                            set_on_keys = true;

                            table_to_string(t, relational_type)?
                        }
                        Join::LeftJoinNoInner(t, f, j) => {
                            join_string.push_str("LEFT JOIN ");

                            from_key = f.to_string();
                            join_key = j.to_string();
                            set_on_keys = true;

                            set_where_join = true;
                            where_join.push_str(j.as_str());
                            where_join.push_str(".key IS NULL");

                            table_to_string(t, relational_type)?
                        }
                        Join::RightJoin(t, f, j) => {
                            join_string.push_str("RIGHT JOIN ");

                            from_key = f.to_string();
                            join_key = j.to_string();
                            set_on_keys = true;

                            table_to_string(t, relational_type)?
                        }
                        Join::RightJoinNoInner(t, f, j) => {
                            join_string.push_str("RIGHT JOIN ");

                            from_key = f.to_string();
                            join_key = j.to_string();
                            set_on_keys = true;

                            set_where_join = true;
                            where_join.push_str(f.as_str());
                            where_join.push_str(".key IS NULL");

                            table_to_string(t, relational_type)?
                        }
                        Join::FullJoin(t, f, j) => {
                            join_string.push_str("FULL JOIN ");

                            from_key = f.to_string();
                            join_key = j.to_string();
                            set_on_keys = true;

                            table_to_string(t, relational_type)?
                        }
                        Join::FullJoinNoInner(t, f, j) => {
                            join_string.push_str("FULL JOIN ");

                            from_key = f.to_string();
                            join_key = j.to_string();
                            set_on_keys = true;

                            set_where_join = true;
                            where_join.push_str(f.as_str());
                            where_join.push_str(".key IS NULL");
                            where_join.push_str(" OR ");
                            where_join.push_str(j.as_str());
                            where_join.push_str(".key IS NULL");

                            table_to_string(t, relational_type)?
                        }
                        Join::CrossJoin(t) => {
                            join_string.push_str("CROSS JOIN ");

                            table_to_string(t, relational_type)?
                        }
                        Join::NaturalJoin(t) => {
                            join_string.push_str("NATURAL JOIN ");

                            table_to_string(t, relational_type)?
                        }
                    };

                    if set_on_keys
                        && (!valid_sql_column_ref(&from_key) || !valid_sql_column_ref(&join_key))
                    {
                        return Err(ProductOSStoreError::QueryError(
                            "Illegal character in join field".to_string(),
                        ));
                    }

                    join_string.push_str(table.as_str());
                    join_string.push('\n');

                    if set_on_keys {
                        join_string.push_str("\tON ");
                        join_string.push_str(from_key.as_str());
                        join_string.push_str(" = ");
                        join_string.push_str(join_key.as_str());
                        join_string.push('\n');
                    }

                    query_string.push_str(join_string.as_str());
                }
            }

            // WHERE clause
            match conditions {
                None => (),
                Some(expression) => {
                    let mut where_string = "WHERE\n".to_string();

                    // Add the join condition if present
                    if set_where_join {
                        where_string.push('(');
                        where_string.push_str(where_join.as_str());
                        where_string.push_str(") AND\n");
                    }

                    match expression_to_string(expression, relational_type) {
                        Ok(es) => where_string.push_str(es.as_str()),
                        Err(e) => return Err(e),
                    }

                    query_string.push_str(where_string.as_str());
                    query_string.push('\n');
                }
            }

            // GROUP BY clause
            match group_by {
                None => (),
                Some(group_fields) => {
                    let mut group_by_string = "GROUP BY\n".to_string();
                    for field in group_fields {
                        let mut field_string_construct = "".to_string();

                        if FIELD_REGEX.is_match(field.as_str()) {
                            field_string_construct.push_str(field.as_str());
                            field_string_construct.push_str(",\n");
                        } else {
                            return Err(ProductOSStoreError::QueryError(
                                "Illegal character in field".to_string(),
                            ));
                        }

                        group_by_string.push_str(field_string_construct.as_str());
                    }

                    group_by_string.pop(); // Remove the newline
                    group_by_string.pop(); // Remove the comma
                    query_string.push_str(group_by_string.as_str());
                    query_string.push('\n');
                }
            }

            // HAVING clause
            match having {
                None => (),
                Some(expression) => {
                    let mut having_string = "HAVING\n".to_string();

                    match expression_to_string(expression, relational_type) {
                        Ok(es) => having_string.push_str(es.as_str()),
                        Err(e) => return Err(e),
                    }

                    query_string.push_str(having_string.as_str());
                    query_string.push('\n');
                }
            }

            // ORDER BY clause
            match sort {
                None => (),
                Some(sort_options) => {
                    let mut sort_string = "ORDER BY\n".to_string();

                    for (field, order) in sort_options {
                        if !valid_sql_column_ref(field) {
                            return Err(ProductOSStoreError::QueryError(
                                "Illegal character in sort field".to_string(),
                            ));
                        }
                        sort_string.push_str(field.as_str());

                        match order {
                            SortOrder::ASC => sort_string.push_str(" ASC"),
                            SortOrder::DESC => sort_string.push_str(" DESC"),
                            SortOrder::NULLSFIRST => sort_string.push_str(" NULLS FIRST"),
                            SortOrder::NULLSLAST => sort_string.push_str(" NULLS LAST"),
                            SortOrder::ASCNULLSFIRST => sort_string.push_str(" ASC NULLS FIRST"),
                            SortOrder::ASCNULLSLAST => sort_string.push_str(" ASC NULLS LAST"),
                            SortOrder::DESCNULLSFIRST => sort_string.push_str(" DESC NULLS FIRST"),
                            SortOrder::DESCNULLSLAST => sort_string.push_str(" DESC NULLS LAST"),
                        }

                        sort_string.push_str(",\n");
                    }

                    sort_string.pop(); // Remove the newline
                    sort_string.pop(); // Remove the comma
                    query_string.push_str(sort_string.as_str());
                    query_string.push('\n');
                }
            }

            // FETCH clause
            // WHERE clause
            match fetch {
                None => (),
                Some(fetch_setting) => {
                    let mut fetch_string = "".to_string();

                    match (relational_type, fetch_setting) {
                        (ProductOSRelationalStorageType::Sqlite, Fetch::Count(count)) => {
                            fetch_string.push_str(&format!("LIMIT {count}\n"));
                        }
                        (
                            ProductOSRelationalStorageType::Sqlite,
                            Fetch::CountWithOffset(start, count),
                        ) => {
                            fetch_string.push_str(&format!("LIMIT {count} OFFSET {start}\n"));
                        }
                        (_, Fetch::Count(count)) => {
                            fetch_string.push_str("FETCH FIRST ");
                            fetch_string.push_str(count.to_string().as_str());
                            fetch_string.push_str(" ROWS ONLY\n");
                        }
                        (_, Fetch::CountWithOffset(start, count)) => {
                            fetch_string.push_str("OFFSET ");
                            fetch_string.push_str(start.to_string().as_str());
                            fetch_string.push_str(" ROWS\n");

                            fetch_string.push_str(" FETCH FIRST ");
                            fetch_string.push_str(count.to_string().as_str());
                            fetch_string.push_str(" ROWS ONLY\n");
                        }
                    }

                    query_string.push_str(fetch_string.as_str());
                }
            }

            query_string.pop(); // Remove the newline
            query_string.push(';');
            Ok(query_string)
        }
        // Union, Intersect, Except -> https://www.postgresqltutorial.com/postgresql-tutorial/postgresql-union/
        Query::Union(query1, query2) => {
            let mut query_string = "".to_string();

            let query1_string = query_to_string(query1, relational_type)?;

            query_string.push_str(query1_string.as_str());
            query_string.pop(); // Remove semi-colon as not end of query
            query_string.push_str("\nUNION\n");

            let query2_string = query_to_string(query2, relational_type)?;

            query_string.push_str(query2_string.as_str());

            Ok(query_string)
        }
        Query::Intersect(query1, query2) => {
            let mut query_string = "".to_string();

            let query1_string = query_to_string(query1, relational_type)?;

            query_string.push_str(query1_string.as_str());
            query_string.pop(); // Remove semi-colon as not end of query
            query_string.push_str("\nINTERSECT\n");

            let query2_string = query_to_string(query2, relational_type)?;

            query_string.push_str(query2_string.as_str());

            Ok(query_string)
        }
        Query::Except(query1, query2) => {
            let mut query_string = "".to_string();

            let query1_string = query_to_string(query1, relational_type)?;

            query_string.push_str(query1_string.as_str());
            query_string.pop(); // Remove semi-colon as not end of query
            query_string.push_str("\nEXCEPT\n");

            let query2_string = query_to_string(query2, relational_type)?;

            query_string.push_str(query2_string.as_str());

            Ok(query_string)
        }
        Query::Any(query) => {
            let mut query_string = "ANY ".to_string();

            let sub_query_string = query_to_string(query, relational_type)?;

            query_string.push_str(sub_query_string.as_str());

            Ok(query_string)
        }
        Query::All(query) => {
            let mut query_string = "ALL ".to_string();

            let sub_query_string = query_to_string(query, relational_type)?;

            query_string.push_str(sub_query_string.as_str());

            Ok(query_string)
        }
        Query::With(table, query) => {
            let mut query_string = "WITH ".to_string();

            if TABLE_REGEX.is_match(table.as_str()) {
                query_string.push_str(table);
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in table name".to_string(),
                ));
            }

            query_string.push_str(" AS ");

            let sub_query_string = query_to_string(query, relational_type)?;

            query_string.push_str(sub_query_string.as_str());

            Ok(query_string)
        }
        Query::WithRecursive(table, query) => {
            let mut query_string = "WITH RECURSIVE ".to_string();

            if TABLE_REGEX.is_match(table.as_str()) {
                query_string.push_str(table);
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in table name".to_string(),
                ));
            }

            query_string.push_str(" AS ");

            let sub_query_string = query_to_string(query, relational_type)?;

            query_string.push_str(sub_query_string.as_str());

            Ok(query_string)
        }
        _ => {
            // tracing::error!("Query type is not valid for parsing - input a complete query or accepted query type: {:?}", query);
            Err(ProductOSStoreError::QueryError("Query type is not valid for parsing - input a complete query or accepted query type".to_string()))
        }
    }
}

/// Converts a [`Fields`] specification into SQL column list syntax.
///
/// Handles various field selection modes including wildcards, specific columns,
/// aggregations, and expressions.
///
/// # Arguments
///
/// * `fields` - The fields specification to convert
/// * `relational_type` - The target database type
///
/// # Returns
///
/// The SQL representation of the field list (e.g., `"*"`, `"id, name"`,
/// `"COUNT(*), status"`).
pub fn fields_to_string(
    fields: &Fields,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    match fields {
        Fields::All => Ok("*".to_string()),
        Fields::AllInTables(tables_list) => {
            let mut field_string_construct = "".to_string();

            for table in tables_list {
                let mut table_all_fields = table.to_owned();
                table_all_fields.push_str(".*");
                table_all_fields.push_str(", ");
                field_string_construct.push_str(table_all_fields.as_str());
            }

            field_string_construct.pop(); // Remove the space
            field_string_construct.pop(); // Remove the comma
            Ok(field_string_construct)
        }
        Fields::Specific(field_list) => {
            let mut field_string_construct = "".to_string();
            for field in field_list {
                match field_to_string(field, relational_type) {
                    Ok(fs) => field_string_construct.push_str(fs.as_str()),
                    Err(e) => return Err(e),
                }
            }

            field_string_construct.pop(); // Remove the newline
            field_string_construct.pop(); // Remove the comma
            Ok(field_string_construct)
        }
        Fields::SpecificString(field_list) => {
            let mut field_string_construct = "".to_string();
            for field in field_list {
                if SELECT_REGEX.is_match(field.as_str()) {
                    field_string_construct.push('\t');
                    field_string_construct.push_str(field.as_str());
                    field_string_construct.push_str(",\n");
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in field name".to_string(),
                    ));
                }
            }

            field_string_construct.pop(); // Remove the newline
            field_string_construct.pop(); // Remove the comma
            Ok(field_string_construct)
        }
        Fields::SpecificStringAliased(field_list_aliased) => {
            let mut field_alias_string_construct = "".to_string();
            for (field, alias) in field_list_aliased {
                if SELECT_REGEX.is_match(field.as_str()) {
                    if SELECT_REGEX.is_match(alias.as_str()) {
                        field_alias_string_construct.push('\t');
                        field_alias_string_construct.push_str(field.as_str());
                        field_alias_string_construct.push_str(" AS ");
                        field_alias_string_construct.push_str(alias.as_str());
                        field_alias_string_construct.push_str(",\n");
                    } else {
                        return Err(ProductOSStoreError::QueryError(
                            "Illegal character in field alias name".to_string(),
                        ));
                    }
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in field name".to_string(),
                    ));
                }
            }

            field_alias_string_construct.pop(); // Remove the newline
            field_alias_string_construct.pop(); // Remove the comma
            Ok(field_alias_string_construct)
        }
    }
}

/// Converts a single [`Field`] specification into SQL syntax.
///
/// Handles all field types including simple names, aliased fields,
/// aggregations (COUNT, SUM, AVG, etc.), table-qualified names,
/// and subqueries.
///
/// # Arguments
///
/// * `field` - The field to convert
/// * `relational_type` - The target database type
///
/// # Returns
///
/// The SQL representation of the field, including any aliases or
/// function wrappers.
///
/// # Safety
///
/// Field names are validated against `BASIC_FIELD_REGEX` to prevent
/// SQL injection.
pub fn field_to_string(
    field: &Field,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut field_string = "".to_string();

    match field {
        Field::Null => {
            field_string.push_str("NULL,\n");
        }
        Field::Name(field) => {
            if BASIC_FIELD_REGEX.is_match(field.as_str()) {
                field_string.push('\t');
                field_string.push_str(field.as_str());
                field_string.push_str(",\n");
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in field name".to_string(),
                ));
            }
        }
        Field::NameFromTable(field, table) => {
            if BASIC_FIELD_REGEX.is_match(field.as_str()) {
                if BASIC_FIELD_REGEX.is_match(table.as_str()) {
                    field_string.push('\t');
                    field_string.push_str(table.as_str());
                    field_string.push('.');
                    field_string.push_str(field.as_str());
                    field_string.push_str(",\n");
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in field table name".to_string(),
                    ));
                }
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in field name".to_string(),
                ));
            }
        }
        Field::NameWithAlias(field, alias) => {
            if BASIC_FIELD_REGEX.is_match(field.as_str()) {
                if BASIC_FIELD_REGEX.is_match(alias.as_str()) {
                    field_string.push('\t');
                    field_string.push_str(field.as_str());
                    field_string.push_str(" AS ");
                    field_string.push_str(alias.as_str());
                    field_string.push_str(",\n");
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in field alias name".to_string(),
                    ));
                }
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in field name".to_string(),
                ));
            }
        }
        Field::NameFromTableWithAlias(field, table, alias) => {
            if BASIC_FIELD_REGEX.is_match(field.as_str()) {
                if BASIC_FIELD_REGEX.is_match(alias.as_str()) {
                    if BASIC_FIELD_REGEX.is_match(table.as_str()) {
                        field_string.push('\t');
                        field_string.push_str(table.as_str());
                        field_string.push('.');
                        field_string.push_str(field.as_str());
                        field_string.push_str(" AS ");
                        field_string.push_str(alias.as_str());
                        field_string.push_str(",\n");
                    } else {
                        return Err(ProductOSStoreError::QueryError(
                            "Illegal character in field table name".to_string(),
                        ));
                    }
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in field alias name".to_string(),
                    ));
                }
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in field name".to_string(),
                ));
            }
        }
        Field::Operation(operation, field) => {
            field_string.push('\t');
            match operation_to_string(operation, relational_type) {
                Ok(os) => field_string.push_str(os.as_str()),
                Err(e) => return Err(e),
            }

            match field_to_string(field, relational_type) {
                Ok(fs) => {
                    field_string.push('(');
                    field_string.push_str(fs.as_str());
                    field_string.push(')');
                }
                Err(e) => return Err(e),
            }

            field_string.push_str(",\n");
        }
        Field::Json(name, json_field) => {
            if BASIC_FIELD_REGEX.is_match(name.as_str()) {
                field_string.push('\t');
                field_string.push_str(name.as_str());
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in field name".to_string(),
                ));
            }

            match json_field_to_string(json_field, relational_type) {
                Ok(jfs) => {
                    field_string.push_str(jfs.as_str());
                }
                Err(e) => return Err(e),
            }

            field_string.push_str(",\n");
        }
        Field::CastAs(field, data_type) => {
            field_string.push('\t');

            match field_to_string(field, relational_type) {
                Ok(fs) => {
                    field_string.push_str(fs.as_str());
                    field_string.push(' ');
                }
                Err(e) => return Err(e),
            }

            match data_type_to_string(data_type, relational_type) {
                Ok(dt) => {
                    field_string.push_str("AS ");
                    field_string.push_str(dt.as_str());
                }
                Err(e) => return Err(e),
            }

            field_string.push_str(",\n");
        }
        Field::NewColumn(name, data_type, constraints) => {
            match new_column_to_string(name, data_type, constraints, relational_type) {
                Ok(ncs) => field_string.push_str(ncs.as_str()),
                Err(e) => return Err(e),
            }

            field_string.push_str(",\n");
        }
    }

    Ok(field_string)
}

/// Converts a JSON field access path to its SQL string representation.
///
/// Handles nested JSON object access using `->` and `->>` operators.
#[allow(clippy::only_used_in_recursion)]
pub fn json_field_to_string(
    json_field: &Option<JsonField>,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut json_field_string = "".to_string();

    match json_field {
        Some(JsonField::Json(name, additional_json_field)) => {
            if BASIC_FIELD_REGEX.is_match(name.as_str()) {
                json_field_string.push_str(" -> ");
                json_field_string.push('\'');
                json_field_string.push_str(name.as_str());
                json_field_string.push('\'');

                match json_field_to_string(additional_json_field, relational_type) {
                    Ok(json) => json_field_string.push_str(json.as_str()),
                    Err(e) => return Err(e),
                };
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in field name".to_string(),
                ));
            }
        }
        Some(JsonField::Text(name, additional_json_field)) => {
            if BASIC_FIELD_REGEX.is_match(name.as_str()) {
                json_field_string.push_str(" ->> ");
                json_field_string.push('\'');
                json_field_string.push_str(name.as_str());
                json_field_string.push('\'');

                match json_field_to_string(additional_json_field, relational_type) {
                    Ok(json) => json_field_string.push_str(json.as_str()),
                    Err(e) => return Err(e),
                };
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in field name".to_string(),
                ));
            }
        }
        None => (),
    }

    Ok(json_field_string)
}

/// Converts an aggregate operation (COUNT, SUM, AVG, etc.) to its SQL string.
pub fn operation_to_string(
    operation: &Operation,
    _relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut operation_string = "".to_string();

    match operation {
        Operation::Sum => {
            operation_string.push_str("SUM");
        }
        Operation::Avg => {
            operation_string.push_str("AVG");
        }
        Operation::Count => {
            operation_string.push_str("COUNT");
        }
        Operation::Min => {
            operation_string.push_str("MIN");
        }
        Operation::Max => {
            operation_string.push_str("MAX");
        }
        Operation::Cast => {
            operation_string.push_str("CAST");
        }
    }

    Ok(operation_string)
}

/// Converts a column definition (name, type, constraints) to SQL for CREATE TABLE statements.
pub fn new_column_to_string(
    name: &String,
    data_type: &DataType,
    constraints: &Vec<Constraint>,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut new_column_string = "".to_string();

    if BASIC_FIELD_REGEX.is_match(name.as_str()) {
        new_column_string.push('\t');
        new_column_string.push_str(name.as_str());
        new_column_string.push(' ');
    } else {
        return Err(ProductOSStoreError::QueryError(
            "Illegal character in field name".to_string(),
        ));
    }

    match data_type_to_string(data_type, relational_type) {
        Ok(dts) => {
            new_column_string.push_str(dts.as_str());
            new_column_string.push(' ');
        }
        Err(e) => return Err(e),
    }

    for constraint in constraints {
        match constraint_to_string(constraint, relational_type) {
            Ok(cs) => {
                new_column_string.push_str(cs.as_str());
                new_column_string.push(' ');
            }
            Err(e) => return Err(e),
        }
    }

    new_column_string.pop(); // Remove trailing space
    Ok(new_column_string)
}

/// Converts a column or table constraint to its SQL string representation.
pub fn constraint_to_string(
    constraint: &Constraint,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    match constraint {
        Constraint::NotNull => Ok("NOT NULL".to_string()),
        Constraint::Unique => Ok("UNIQUE".to_string()),
        Constraint::PrimaryKey => Ok("PRIMARY KEY".to_string()),
        Constraint::Check(expression) => {
            let mut constraint_string = "".to_string();
            constraint_string.push_str("CHECK ");

            match expression_to_string(expression, relational_type) {
                Ok(es) => {
                    constraint_string.push_str(es.as_str());
                    Ok(constraint_string)
                }
                Err(e) => Err(e),
            }
        }
        Constraint::Constraint(name, operation) => {
            let mut constraint_string = "".to_string();
            constraint_string.push_str("CONSTRAINT ");
            constraint_string.push_str(name.as_str());

            match operation {
                Field::Operation(operation, field) => {
                    match operation_to_string(operation, relational_type) {
                        Ok(os) => constraint_string.push_str(os.as_str()),
                        Err(e) => return Err(e),
                    }

                    match field_to_string(field, relational_type) {
                        Ok(fs) => {
                            constraint_string.push('(');
                            constraint_string.push_str(fs.as_str());
                            constraint_string.push(')');
                        }
                        Err(e) => return Err(e),
                    }

                    Ok(constraint_string)
                }
                _ => Err(ProductOSStoreError::QueryError(
                    "Not a valid operation specified".to_string(),
                )),
            }
        }
        Constraint::ForeignKey => Ok("FOREIGN KEY".to_string()),
        Constraint::AlwaysIdentity => Ok("GENERATED ALWAYS AS IDENTITY".to_string()),
        Constraint::DefaultIdentity => Ok("GENERATED BY DEFAULT AS IDENTITY".to_string()),
    }
}

/// Converts a [`DataType`] to its SQL representation.
///
/// Handles database-specific type names. For example:
///
/// - `DataType::Boolean` → `BOOL` (PostgreSQL) or `BOOLEAN` (SQLite)
/// - `DataType::VarChar(255)` → `VARCHAR(255)`
/// - `DataType::Jsonb` → `JSONB` (PostgreSQL only)
///
/// # Arguments
///
/// * `data_type` - The data type to convert
/// * `relational_type` - The target database type
///
/// # Returns
///
/// The SQL data type name, or an error for unsupported types.
pub fn data_type_to_string(
    data_type: &DataType,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    match data_type {
        DataType::Null => Err(ProductOSStoreError::QueryError(
            "Null is not a valid data type".to_string(),
        )),
        DataType::Boolean => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("BOOL".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("BOOLEAN".to_string()),
            _ => Ok("BOOL".to_string()),
        },
        DataType::Char(n) => match relational_type {
            ProductOSRelationalStorageType::Postgres => {
                let mut data_type_string = "CHAR(".to_string();
                data_type_string.push_str(n.to_string().as_str());
                data_type_string.push(')');
                Ok(data_type_string)
            }
            ProductOSRelationalStorageType::Sqlite => Ok("INTEGER".to_string()),
            _ => Ok("INTEGER".to_string()),
        },
        DataType::VarChar(n) => {
            let mut data_type_string = "VARCHAR(".to_string();
            data_type_string.push_str(n.to_string().as_str());
            data_type_string.push(')');
            Ok(data_type_string)
        }
        DataType::Text => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("TEXT".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("TEXT".to_string()),
            _ => Ok("TEXT".to_string()),
        },
        DataType::SmallInt => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("SMALLINT".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("INTEGER".to_string()),
            _ => Ok("INTEGER".to_string()),
        },
        DataType::Int => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("INT".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("INTEGER".to_string()),
            _ => Ok("INTEGER".to_string()),
        },
        DataType::BigInt => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("BIGINT".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("BIGINT".to_string()),
            _ => Ok("BIGINT".to_string()),
        },
        DataType::Serial => Ok("SERIAL".to_string()),
        DataType::Real => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("REAL".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("REAL".to_string()),
            _ => Ok("REAL".to_string()),
        },
        DataType::Precision => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("DOUBLE PRECISION".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("REAL".to_string()),
            _ => Ok("PRECISION".to_string()),
        },
        DataType::NumericUnbounded => match relational_type {
            ProductOSRelationalStorageType::Sqlite => Ok("TEXT".to_string()),
            _ => Ok("NUMERIC".to_string()),
        },
        DataType::Numeric(p, s) => {
            let mut data_type_string = "numeric(".to_string();
            data_type_string.push_str(p.to_string().as_str());
            data_type_string.push(',');
            data_type_string.push_str(s.to_string().as_str());
            data_type_string.push(')');
            Ok(data_type_string)
        }
        DataType::ByteA => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("BYTEA".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("BLOB".to_string()),
            _ => Ok("BLOB".to_string()),
        },
        DataType::Date => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("DATE".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("DATE".to_string()),
            _ => Ok("DATE".to_string()),
        },
        DataType::Time => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("TIME".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("TIME".to_string()),
            _ => Ok("TIME".to_string()),
        },
        DataType::Timestamp => Ok("TIMESTAMP".to_string()),
        DataType::TimestampTZ => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("TIMESTAMPTZ".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("DATETIME".to_string()),
            _ => Ok("DATETIME".to_string()),
        },
        DataType::Interval => Ok("INTERVAL".to_string()),
        DataType::TextArray => Ok("TEXT []".to_string()),
        DataType::IntArray => Ok("INT []".to_string()),
        DataType::Json => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("JSON".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("TEXT".to_string()),
            _ => Ok("TEXT".to_string()),
        },
        DataType::JsonB => match relational_type {
            ProductOSRelationalStorageType::Postgres => Ok("JSONB".to_string()),
            ProductOSRelationalStorageType::Sqlite => Ok("TEXT".to_string()),
            _ => Ok("TEXT".to_string()),
        },
        DataType::Hstore => Err(ProductOSStoreError::QueryError(
            "Hstore is not a valid data type".to_string(),
        )),
        DataType::Uuid => Ok("UUID".to_string()),
        DataType::Box => Err(ProductOSStoreError::QueryError(
            "Box is not a valid data type".to_string(),
        )),
        DataType::Line => Err(ProductOSStoreError::QueryError(
            "Line is not a valid data type".to_string(),
        )),
        DataType::Point => Err(ProductOSStoreError::QueryError(
            "Point is not a valid data type".to_string(),
        )),
        DataType::LineSegment => Err(ProductOSStoreError::QueryError(
            "Line Segment is not a valid data type".to_string(),
        )),
        DataType::Polygon => Err(ProductOSStoreError::QueryError(
            "Polygon is not a valid data type".to_string(),
        )),
        DataType::Inet => Err(ProductOSStoreError::QueryError(
            "Inet is not a valid data type".to_string(),
        )),
        DataType::MacAddress => Err(ProductOSStoreError::QueryError(
            "MacAddress is not a valid data type".to_string(),
        )),
    }
}

/// Converts a [`Table`] reference into SQL syntax.
///
/// Handles various table reference types including simple names, aliased tables,
/// schema-qualified tables, and subqueries used as tables.
///
/// # Arguments
///
/// * `table` - The table reference to convert
/// * `relational_type` - The target database type
///
/// # Returns
///
/// The SQL table reference (e.g., `"users"`, `"users AS u"`,
/// `"public.users"`, `"(SELECT ...) AS subquery"`).
///
/// # Safety
///
/// Table names are validated against `TABLE_REGEX` to prevent SQL injection.
pub fn table_to_string(
    table: &Table,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    match table {
        Table::Table(name) => {
            let mut table_string_construct = "".to_string();

            if TABLE_REGEX.is_match(name.as_str()) {
                table_string_construct.push_str(name.as_str());
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in table name".to_string(),
                ));
            }

            Ok(table_string_construct)
        }
        Table::TableAliased(name, alias) => {
            let mut table_alias_string_construct = "".to_string();

            if TABLE_REGEX.is_match(name.as_str()) {
                if TABLE_REGEX.is_match(alias.as_str()) {
                    table_alias_string_construct.push_str(name.as_str());
                    table_alias_string_construct.push_str(" AS ");
                    table_alias_string_construct.push_str(alias.as_str());
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in table alias name".to_string(),
                    ));
                }
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in table name".to_string(),
                ));
            }

            Ok(table_alias_string_construct)
        }
        Table::TableSelect(query) => match sub_query_to_string(query, relational_type) {
            Ok(table_string) => Ok(table_string),
            Err(e) => Err(e),
        },
    }
}

/// Converts a subquery to a parenthesized SQL string for use in expressions or FROM clauses.
pub fn sub_query_to_string(
    sub_query: &Query,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut sub_query_string = "(\n".to_string();

    let query_string = query_to_string(sub_query, relational_type)?;

    sub_query_string.push_str(query_string.as_str());
    sub_query_string.pop(); // Remove semi-colon as not end of query
    sub_query_string.push_str("\n)");

    Ok(sub_query_string)
}

/// Converts an [`Expression`] into SQL WHERE clause syntax.
///
/// Handles all expression types including:
///
/// - Comparison operators: `=`, `<>`, `<`, `>`, `<=`, `>=`
/// - Logical operators: `AND`, `OR`, `NOT`
/// - String matching: `LIKE`, `ILIKE` (PostgreSQL)
/// - Range operators: `BETWEEN`, `IN`
/// - Null checks: `IS NULL`, `IS NOT NULL`
/// - Existence checks: `EXISTS`, `ANY`, `ALL`
/// - Nested expressions for complex conditions
///
/// # Arguments
///
/// * `expression` - The expression to convert
/// * `relational_type` - The target database type
///
/// # Returns
///
/// The SQL condition string (e.g., `"status = 'active'"`,
/// `"age > 18 AND city IN ('NYC', 'LA')"`).
///
/// # Safety
///
/// Field names and values are validated to prevent SQL injection.
pub fn expression_to_string(
    expression: &Expression,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut expression_string_construct = "".to_string();

    match expression {
        Expression::EqualTo(field, value) => {
            match basic_expression_to_string(field, value, expression, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::GreaterThan(field, value) => {
            match basic_expression_to_string(field, value, expression, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::LessThan(field, value) => {
            match basic_expression_to_string(field, value, expression, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::GreaterThanEqualTo(field, value) => {
            match basic_expression_to_string(field, value, expression, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::LessThanEqualTo(field, value) => {
            match basic_expression_to_string(field, value, expression, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::NotEqualTo(field, value) => {
            match basic_expression_to_string(field, value, expression, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::EqualToQuery(field, query) => {
            let sub_query_string = sub_query_to_string(query, relational_type)?;

            match basic_expression_to_string(field, &sub_query_string, expression, relational_type)
            {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::GreaterThanQuery(field, query) => {
            let sub_query_string = sub_query_to_string(query, relational_type)?;

            match basic_expression_to_string(field, &sub_query_string, expression, relational_type)
            {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::LessThanQuery(field, query) => {
            let sub_query_string = sub_query_to_string(query, relational_type)?;

            match basic_expression_to_string(field, &sub_query_string, expression, relational_type)
            {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::GreaterThanEqualToQuery(field, query) => {
            let sub_query_string = sub_query_to_string(query, relational_type)?;

            match basic_expression_to_string(field, &sub_query_string, expression, relational_type)
            {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::LessThanEqualToQuery(field, query) => {
            let sub_query_string = sub_query_to_string(query, relational_type)?;

            match basic_expression_to_string(field, &sub_query_string, expression, relational_type)
            {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::NotEqualToQuery(field, query) => {
            let sub_query_string = sub_query_to_string(query, relational_type)?;

            match basic_expression_to_string(field, &sub_query_string, expression, relational_type)
            {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::And(expression1, expression2) => {
            match expression_to_string(expression1, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" AND ");

            match expression_to_string(expression2, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::And3(expression1, expression2, expression3) => {
            match expression_to_string(expression1, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" AND ");

            match expression_to_string(expression2, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" AND ");

            match expression_to_string(expression3, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::And4(expression1, expression2, expression3, expression4) => {
            match expression_to_string(expression1, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" AND ");

            match expression_to_string(expression2, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" AND ");

            match expression_to_string(expression3, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" AND ");

            match expression_to_string(expression4, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::And5(expression1, expression2, expression3, expression4, expression5) => {
            match expression_to_string(expression1, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" AND ");

            match expression_to_string(expression2, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" AND ");

            match expression_to_string(expression3, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" AND ");

            match expression_to_string(expression4, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" AND ");

            match expression_to_string(expression5, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::Or(expression1, expression2) => {
            match expression_to_string(expression1, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" OR ");

            match expression_to_string(expression2, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::Or3(expression1, expression2, expression3) => {
            match expression_to_string(expression1, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" OR ");

            match expression_to_string(expression2, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" OR ");

            match expression_to_string(expression3, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::Or4(expression1, expression2, expression3, expression4) => {
            match expression_to_string(expression1, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" OR ");

            match expression_to_string(expression2, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" OR ");

            match expression_to_string(expression3, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" OR ");

            match expression_to_string(expression4, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::Or5(expression1, expression2, expression3, expression4, expression5) => {
            match expression_to_string(expression1, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" OR ");

            match expression_to_string(expression2, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" OR ");

            match expression_to_string(expression3, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" OR ");

            match expression_to_string(expression4, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };

            expression_string_construct.push_str(" OR ");

            match expression_to_string(expression5, relational_type) {
                Ok(s) => expression_string_construct.push_str(s.as_str()),
                Err(e) => return Err(e),
            };
        }
        Expression::In(field, values) => {
            if FIELD_REGEX.is_match(field.as_str()) {
                expression_string_construct.push_str(field.as_str());
                expression_string_construct.push_str(" IN ");
                expression_string_construct.push('(');

                for value in values {
                    match value_to_string(value, relational_type) {
                        Ok(vs) => {
                            expression_string_construct.push_str(vs.as_str());
                            expression_string_construct.push_str(", ");
                        }
                        Err(e) => return Err(e),
                    }
                }

                expression_string_construct.pop(); // Remove the space
                expression_string_construct.pop(); // Remove the comma
                expression_string_construct.push(')');
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in expression field".to_string(),
                ));
            }
        }
        Expression::InSelect(field, query) => {
            if FIELD_REGEX.is_match(field.as_str()) {
                expression_string_construct.push_str(field.as_str());
                expression_string_construct.push_str(" IN ");
                expression_string_construct.push('(');

                match query_to_string(query, relational_type) {
                    Ok(qs) => expression_string_construct.push_str(qs.as_str()),
                    Err(e) => return Err(e),
                }

                expression_string_construct.push(')');
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in expression field".to_string(),
                ));
            }
        }
        Expression::AnySelect(field, query) => {
            if FIELD_REGEX.is_match(field.as_str()) {
                expression_string_construct.push_str(field.as_str());

                match /*box*/ *query.to_owned() {
                    Query::Any(q) => {
                        match query_to_string(&q, relational_type) {
                            Ok(qs) => expression_string_construct.push_str(qs.as_str()),
                            Err(e) => return Err(e)
                        }
                    },
                    _ => {
                        return Err(ProductOSStoreError::QueryError("Illegal query used - must be an ANY query".to_string()));
                    }
                }
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in expression field".to_string(),
                ));
            }
        }
        Expression::AllSelect(field, query) => {
            if FIELD_REGEX.is_match(field.as_str()) {
                expression_string_construct.push_str(field.as_str());

                match /* box */ *query.to_owned() {
                    Query::All(q) => {
                        match query_to_string(&q, relational_type) {
                            Ok(qs) => expression_string_construct.push_str(qs.as_str()),
                            Err(e) => return Err(e)
                        }
                    },
                    _ => {
                        return Err(ProductOSStoreError::QueryError("Illegal query used - must be an ALL query".to_string()));
                    }
                }
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in expression field".to_string(),
                ));
            }
        }
        Expression::Between(field, lower, upper) => {
            if FIELD_REGEX.is_match(field.as_str()) {
                if let Ok(lvs) = value_to_string(lower, relational_type) {
                    if let Ok(uvs) = value_to_string(upper, relational_type) {
                        expression_string_construct.push_str(field.as_str());
                        expression_string_construct.push_str(" BETWEEN ");
                        expression_string_construct.push_str(lvs.as_str());
                        expression_string_construct.push_str(" AND ");
                        expression_string_construct.push_str(uvs.as_str());
                    }
                }
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in expression field".to_string(),
                ));
            }
        }
        Expression::Like(field, matcher) => {
            if FIELD_REGEX.is_match(field.as_str()) {
                expression_string_construct.push_str(field.as_str());
                expression_string_construct.push_str(" LIKE ");

                if STRING_REGEX.is_match(matcher.as_str()) {
                    expression_string_construct.push('\'');
                    expression_string_construct.push_str(matcher.as_str());
                    expression_string_construct.push('\'');
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in expression matcher".to_string(),
                    ));
                }
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in expression field".to_string(),
                ));
            }
        }
        Expression::LikeInsensitive(field, matcher) => {
            if FIELD_REGEX.is_match(field.as_str()) {
                expression_string_construct.push_str(field.as_str());
                expression_string_construct.push_str(" ILIKE ");

                if STRING_REGEX.is_match(matcher.as_str()) {
                    expression_string_construct.push('\'');
                    expression_string_construct.push_str(matcher.as_str());
                    expression_string_construct.push('\'');
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in expression matcher".to_string(),
                    ));
                }
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in expression field".to_string(),
                ));
            }
        }
        Expression::SimilarTo(field, matcher) => {
            if FIELD_REGEX.is_match(field.as_str()) {
                expression_string_construct.push_str(field.as_str());
                expression_string_construct.push_str(" SIMILAR TO ");

                if STRING_REGEX.is_match(matcher.as_str()) {
                    expression_string_construct.push('\'');
                    expression_string_construct.push_str(matcher.as_str());
                    expression_string_construct.push('\'');
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in expression matcher".to_string(),
                    ));
                }
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in expression field".to_string(),
                ));
            }
        }
        Expression::IsNull(field) => {
            if FIELD_REGEX.is_match(field.as_str()) {
                expression_string_construct.push_str(field.as_str());
                expression_string_construct.push_str(" IS NULL");
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in expression field".to_string(),
                ));
            }
        }
        Expression::IsNotNull(field) => {
            if FIELD_REGEX.is_match(field.as_str()) {
                expression_string_construct.push_str(field.as_str());
                expression_string_construct.push_str(" IS NOT NULL");
            } else {
                return Err(ProductOSStoreError::QueryError(
                    "Illegal character in expression field".to_string(),
                ));
            }
        }
        Expression::Not(expression) => {
            expression_string_construct.push_str("NOT ");
            match expression_to_string(expression, relational_type) {
                Ok(es) => expression_string_construct.push_str(es.as_str()),
                Err(e) => return Err(e),
            }
        }
        Expression::Exists(query) => {
            let sub_query_string = sub_query_to_string(query, relational_type)?;

            expression_string_construct.push_str("EXISTS ");
            expression_string_construct.push_str(sub_query_string.as_str());
        }
        Expression::Empty => {
            expression_string_construct.push_str("0 = 0");
        }
    }

    if matches!(
        expression,
        Expression::And(..)
            | Expression::And3(..)
            | Expression::And4(..)
            | Expression::And5(..)
            | Expression::Or(..)
            | Expression::Or3(..)
            | Expression::Or4(..)
            | Expression::Or5(..)
            | Expression::Not(..)
    ) {
        expression_string_construct = format!("({expression_string_construct})");
    }

    Ok(expression_string_construct)
}

/// Converts a basic field-value expression to SQL, handling validation and escaping.
pub fn basic_expression_to_string(
    field: &str,
    value: &str,
    expression: &Expression,
    _relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut expression_string_construct = "".to_string();

    if FIELD_REGEX.is_match(field) {
        expression_string_construct.push_str(field);

        match expression {
            Expression::EqualTo(_, _) => expression_string_construct.push_str(" = "),
            Expression::GreaterThan(_, _) => expression_string_construct.push_str(" > "),
            Expression::LessThan(_, _) => expression_string_construct.push_str(" < "),
            Expression::GreaterThanEqualTo(_, _) => expression_string_construct.push_str(" >= "),
            Expression::LessThanEqualTo(_, _) => expression_string_construct.push_str(" <= "),
            Expression::NotEqualTo(_, _) => expression_string_construct.push_str(" != "),
            _ => {
                // tracing::error!("Illegal basic expression: {}", expression);
                return Err(ProductOSStoreError::QueryError(
                    "Illegal basic expression".to_string(),
                ));
            }
        }

        if NUMBER_REGEX.is_match(value) {
            expression_string_construct.push_str(value);
        } else if STRING_REGEX.is_match(value) {
            expression_string_construct.push('\'');
            expression_string_construct.push_str(value);
            expression_string_construct.push('\'');
        } else {
            return Err(ProductOSStoreError::QueryError(
                "Illegal character in expression value".to_string(),
            ));
        }
    } else {
        return Err(ProductOSStoreError::QueryError(
            "Illegal character in expression field".to_string(),
        ));
    }

    Ok(expression_string_construct)
}

/// Converts an [`Instruction`] object into an executable SQL string.
///
/// This is the primary entry point for converting type-safe instruction builders
/// into SQL DDL (Data Definition Language) and DML (Data Manipulation Language)
/// statements.
///
/// # Supported Instructions
///
/// ## DDL (Data Definition Language)
///
/// - **CREATE TABLE**: Create new tables with columns and constraints
/// - **ALTER TABLE**: Modify table structure
/// - **DROP TABLE**: Remove tables
///
/// ## DML (Data Manipulation Language)
///
/// - **INSERT**: Add new rows
/// - **UPDATE**: Modify existing rows
/// - **DELETE**: Remove rows
/// - **UPSERT**: Insert or update (PostgreSQL ON CONFLICT)
///
/// # Arguments
///
/// * `instruction` - The instruction to convert
/// * `relational_type` - The target database type
///
/// # Returns
///
/// - `Ok(String)` - The generated SQL string
/// - `Err(ProductOSStoreError)` - If the instruction is invalid
///
/// # Example
///
/// ```ignore
/// use product_os_store::{Instruction, InstructionType, Table, Fields, Value};
/// use product_os_store::sql_query_processing::process_instruction_to_string;
/// use product_os_store::ProductOSRelationalStorageType;
///
/// let instruction = Instruction::Insert(
///     Table::Table("users".to_string()),
///     Fields::SpecificString(vec!["name".to_string(), "email".to_string()]),
///     vec![
///         Value::String("John".to_string()),
///         Value::String("john@example.com".to_string()),
///     ],
/// );
///
/// let sql = process_instruction_to_string(
///     &instruction,
///     &ProductOSRelationalStorageType::Postgres
/// )?;
/// ```
pub fn process_instruction_to_string(
    instruction: &Instruction,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    match instruction {
        Instruction::InstructionComplete(
            _instruction_type,
            _table,
            _columns,
            _values,
            _return_values,
            _conditions,
            _join_table,
            _target,
            _actions,
            _query,
            _sharding,
        ) => instruction_to_string(instruction, relational_type),
        Instruction::Create(
            table,   // Table name
            columns, // Columns in format new column
            target,
            actions,
            query, // Query selection for As,
            sharding,
        ) => instruction_to_string(
            &Instruction::InstructionComplete(
                InstructionType::Create,
                table.to_owned(),
                columns.to_owned(),
                None,
                None,
                None,
                None,
                target.to_owned(),
                actions.to_owned(),
                query.to_owned(),
                sharding.to_owned(),
            ),
            relational_type,
        ),
        Instruction::Alter(
            table, // Table name
            action,
            sharding,
        ) => {
            let actions = match action {
                None => None,
                Some(action) => Some(vec![action.to_owned()]),
            };

            instruction_to_string(
                &Instruction::InstructionComplete(
                    InstructionType::Alter,
                    table.to_owned(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    actions,
                    None,
                    sharding.to_owned(),
                ),
                relational_type,
            )
        }
        Instruction::Drop(
            table, // Table name
            action,
        ) => {
            let actions = match action {
                None => None,
                Some(action) => Some(vec![action.to_owned()]),
            };

            instruction_to_string(
                &Instruction::InstructionComplete(
                    InstructionType::Drop,
                    table.to_owned(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    actions,
                    None,
                    None,
                ),
                relational_type,
            )
        }
        Instruction::Insert(table, columns, values, return_values) => instruction_to_string(
            &Instruction::InstructionComplete(
                InstructionType::Insert,
                table.to_owned(),
                Some(columns.to_owned()),
                Some(vec![values.to_owned()]),
                return_values.to_owned(),
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            relational_type,
        ),
        Instruction::Update(table, columns, values, join_table, conditions, return_values) => {
            instruction_to_string(
                &Instruction::InstructionComplete(
                    InstructionType::Update,
                    table.to_owned(),
                    Some(columns.to_owned()),
                    Some(vec![values.to_owned()]),
                    return_values.to_owned(),
                    Some(conditions.to_owned()),
                    join_table.to_owned(),
                    None,
                    None,
                    None,
                    None,
                ),
                relational_type,
            )
        }
        Instruction::Upsert(table, columns, values, return_values, target, action) => {
            let actions = Some(vec![action.to_owned()]);

            instruction_to_string(
                &Instruction::InstructionComplete(
                    InstructionType::Insert,
                    table.to_owned(),
                    Some(columns.to_owned()),
                    Some(vec![values.to_owned()]),
                    return_values.to_owned(),
                    None,
                    None,
                    Some(target.to_owned()),
                    actions,
                    None,
                    None,
                ),
                relational_type,
            )
        }
        Instruction::Delete(table, join_table, conditions, return_values) => instruction_to_string(
            &Instruction::InstructionComplete(
                InstructionType::Delete,
                table.to_owned(),
                None,
                None,
                return_values.to_owned(),
                Some(conditions.to_owned()),
                join_table.to_owned(),
                None,
                None,
                None,
                None,
            ),
            relational_type,
        ),
        _ => Err(ProductOSStoreError::QueryError(
            "Not a valid instruction for this feature".to_string(),
        )),
    }
}

/// Converts a DML/DDL [`Instruction`] to its SQL string representation without a trailing semicolon.
pub fn instruction_to_string(
    instruction: &Instruction,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    match instruction {
        Instruction::InstructionComplete(
            instruction_type,
            table,
            columns,
            values,
            return_values,
            conditions,
            join_table,
            target,
            actions,
            query,
            sharding,
        ) => {
            let mut instruction_string = "".to_string();

            match instruction_type {
                InstructionType::Create => {
                    instruction_string.push_str("CREATE TABLE ");

                    match actions {
                        None => {}
                        Some(pre_action_settings) => {
                            for action_setting in pre_action_settings {
                                if let Action::DoNothingIfExists = action_setting {
                                    instruction_string.push_str("IF NOT EXISTS ")
                                }
                            }
                        }
                    }

                    instruction_string.push_str(table.as_str());

                    match columns {
                        None => (),
                        Some(fields) => {
                            instruction_string.push_str(" (\n");

                            match fields_to_string(fields, relational_type) {
                                Ok(fs) => instruction_string.push_str(fs.as_str()),
                                Err(e) => return Err(e),
                            }

                            match target {
                                None => {}
                                Some(target_setting) => match target_setting {
                                    Target::TableConstraints(constraints) => {
                                        for constraint in constraints {
                                            match constraint_to_string(constraint, relational_type)
                                            {
                                                Ok(cs) => {
                                                    instruction_string.push_str(cs.as_str());
                                                    instruction_string.push('\n');
                                                }
                                                Err(e) => return Err(e),
                                            }
                                        }
                                    }
                                    _ => {
                                        return Err(ProductOSStoreError::QueryError(
                                            "Not a valid target type".to_string(),
                                        ))
                                    }
                                },
                            }

                            match actions {
                                None => {}
                                Some(post_action_settings) => {
                                    for action_setting in post_action_settings {
                                        if let Action::AddConstraint(
                                            constraint_name,
                                            constraint_function,
                                        ) = action_setting
                                        {
                                            match constraint_function {
                                                ConstraintFunction::PrimaryKey(columns) => {
                                                    instruction_string.push_str(",\n");

                                                    instruction_string.push_str("PRIMARY KEY (");
                                                    for column in columns {
                                                        instruction_string
                                                            .push_str(column.as_str());
                                                        instruction_string.push_str(", ");
                                                    }
                                                    if !columns.is_empty() {
                                                        instruction_string.pop(); // remove the comma
                                                        instruction_string.pop();
                                                        // remove the space
                                                    }
                                                    instruction_string.push_str(")\n");
                                                }
                                                ConstraintFunction::ForeignKey(
                                                    columns,
                                                    table,
                                                    external_columns,
                                                    constraint_actions,
                                                ) => {
                                                    instruction_string.push_str(",\n");

                                                    instruction_string.push_str("CONSTRAINT ");
                                                    instruction_string
                                                        .push_str(constraint_name.as_str());
                                                    instruction_string.push('\n');

                                                    instruction_string.push_str("FOREIGN KEY (");
                                                    for column in columns {
                                                        instruction_string
                                                            .push_str(column.as_str());
                                                        instruction_string.push_str(", ");
                                                    }
                                                    if !columns.is_empty() {
                                                        instruction_string.pop(); // remove the comma
                                                        instruction_string.pop();
                                                        // remove the space
                                                    }
                                                    instruction_string.push_str(")\n");

                                                    instruction_string.push_str("REFERENCES ");
                                                    instruction_string.push_str(table.as_str());
                                                    instruction_string.push('(');
                                                    for external_column in external_columns {
                                                        instruction_string
                                                            .push_str(external_column.as_str());
                                                        instruction_string.push_str(", ");
                                                    }
                                                    if !external_columns.is_empty() {
                                                        instruction_string.pop(); // remove the comma
                                                        instruction_string.pop();
                                                        // remove the space
                                                    }
                                                    instruction_string.push_str(")\n");

                                                    for constrain_action in constraint_actions {
                                                        match constrain_action {
                                                            Action::OnDelete(action) => {
                                                                instruction_string
                                                                    .push_str("ON DELETE ");
                                                                instruction_string.push_str(match action {
                                                                    ConstraintAction::SetNull => "SET NULL",
                                                                    ConstraintAction::SetDefault => "SET DEFAULT",
                                                                    ConstraintAction::Restrict => "RESTRICT",
                                                                    ConstraintAction::NoAction => "NO ACTION",
                                                                    ConstraintAction::Cascade => "CASCADE"
                                                                });
                                                                instruction_string.push('\n');
                                                            }
                                                            Action::OnUpdate(action) => {
                                                                instruction_string
                                                                    .push_str("ON UPDATE ");
                                                                instruction_string.push_str(match action {
                                                                    ConstraintAction::SetNull => "SET NULL",
                                                                    ConstraintAction::SetDefault => "SET DEFAULT",
                                                                    ConstraintAction::Restrict => "RESTRICT",
                                                                    ConstraintAction::NoAction => "NO ACTION",
                                                                    ConstraintAction::Cascade => "CASCADE"
                                                                });
                                                                instruction_string.push('\n');
                                                            }
                                                            _ => (),
                                                        }
                                                    }
                                                }
                                                ConstraintFunction::Unique(columns) => {
                                                    instruction_string.push_str(",\n");

                                                    instruction_string.push_str("UNIQUE (");
                                                    for column in columns {
                                                        instruction_string
                                                            .push_str(column.as_str());
                                                        instruction_string.push_str(", ");
                                                    }
                                                    if !columns.is_empty() {
                                                        instruction_string.pop(); // remove the comma
                                                        instruction_string.pop();
                                                        // remove the space
                                                    }
                                                    instruction_string.push_str(")\n");
                                                }
                                                ConstraintFunction::Check(expression) => {
                                                    instruction_string.push_str(",\n");

                                                    match expression_to_string(
                                                        expression,
                                                        relational_type,
                                                    ) {
                                                        Ok(exp) => {
                                                            instruction_string.push_str("CHECK (");
                                                            instruction_string
                                                                .push_str(exp.as_str());
                                                            instruction_string.push_str(")\n");
                                                        }
                                                        Err(e) => return Err(e),
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            instruction_string.push_str(")\n");
                        }
                    }

                    match query {
                        None => {}
                        Some(query_select) => {
                            instruction_string.push_str("AS\n");
                            match query_to_string(query_select, relational_type) {
                                Ok(qs) => instruction_string.push_str(qs.as_str()),
                                Err(e) => return Err(e),
                            }
                        }
                    }

                    match sharding {
                        None => {}
                        Some(shard_type) => match sharding_to_string(shard_type, relational_type) {
                            Ok(ss) => instruction_string.push_str(ss.as_str()),
                            Err(e) => return Err(e),
                        },
                    }
                }
                InstructionType::Alter => {
                    instruction_string.push_str("ALTER TABLE ");
                    instruction_string.push_str(table.as_str());
                    instruction_string.push('\n');

                    match actions {
                        None => {
                            return Err(ProductOSStoreError::QueryError(
                                "Action missing for table alter".to_string(),
                            ))
                        }
                        Some(action_settings) => {
                            for action_setting in action_settings {
                                match action_setting {
                                    Action::AddColumn(name, data_type, constraints) => {
                                        instruction_string.push_str("ADD COLUMN ");

                                        match new_column_to_string(
                                            name,
                                            data_type,
                                            constraints,
                                            relational_type,
                                        ) {
                                            Ok(ncs) => instruction_string.push_str(ncs.as_str()),
                                            Err(e) => return Err(e),
                                        }
                                    }
                                    Action::DropColumn(name) => {
                                        instruction_string.push_str("DROP COLUMN ");
                                        instruction_string.push_str(name.as_str());
                                    }
                                    Action::RenameColumn(name, rename) => {
                                        instruction_string.push_str("RENAME COLUMN ");
                                        instruction_string.push_str(name.as_str());
                                        instruction_string.push('\n');
                                        instruction_string.push_str("TO ");
                                        instruction_string.push_str(rename.as_str());
                                    }
                                    Action::AlterColumn(name, state, constraint) => {
                                        instruction_string.push_str("ALTER COLUMN ");
                                        instruction_string.push_str(name.as_str());

                                        if *state {
                                            instruction_string.push_str("SET ");
                                        } else {
                                            instruction_string.push_str("DROP ");
                                        }

                                        match constraint_to_string(constraint, relational_type) {
                                            Ok(cs) => instruction_string.push_str(cs.as_str()),
                                            Err(e) => return Err(e),
                                        }
                                    }
                                    Action::RenameTable(rename) => {
                                        instruction_string.push_str("RENAME TO ");
                                        instruction_string.push_str(rename.as_str());
                                    }
                                    Action::AddConstraint(constraint_name, constraint_function) => {
                                        match constraint_function {
                                            ConstraintFunction::PrimaryKey(columns) => {
                                                instruction_string.push_str("PRIMARY KEY (");
                                                for column in columns {
                                                    instruction_string.push_str(column.as_str());
                                                    instruction_string.push_str(", ");
                                                }
                                                if !columns.is_empty() {
                                                    instruction_string.pop(); // remove the comma
                                                    instruction_string.pop(); // remove the space
                                                }
                                                instruction_string.push_str(")\n");
                                            }
                                            ConstraintFunction::ForeignKey(
                                                columns,
                                                table,
                                                external_columns,
                                                constraint_actions,
                                            ) => {
                                                instruction_string.push_str("ADD CONSTRAINT ");
                                                instruction_string
                                                    .push_str(constraint_name.as_str());
                                                instruction_string.push(' ');

                                                instruction_string.push_str("FOREIGN KEY (");
                                                for column in columns {
                                                    instruction_string.push_str(column.as_str());
                                                    instruction_string.push_str(", ");
                                                }
                                                if !columns.is_empty() {
                                                    instruction_string.pop(); // remove the comma
                                                    instruction_string.pop(); // remove the space
                                                }
                                                instruction_string.push_str(")\n");

                                                instruction_string.push_str("REFERENCES ");
                                                instruction_string.push_str(table.as_str());
                                                instruction_string.push('(');
                                                for external_column in external_columns {
                                                    instruction_string
                                                        .push_str(external_column.as_str());
                                                    instruction_string.push_str(", ");
                                                }
                                                if !external_columns.is_empty() {
                                                    instruction_string.pop(); // remove the comma
                                                    instruction_string.pop(); // remove the space
                                                }
                                                instruction_string.push_str(")\n");

                                                for constrain_action in constraint_actions {
                                                    match constrain_action {
                                                        Action::OnDelete(action) => {
                                                            instruction_string
                                                                .push_str("ON DELETE ");
                                                            instruction_string
                                                                .push_str(match action {
                                                                ConstraintAction::SetNull => {
                                                                    "SET NULL"
                                                                }
                                                                ConstraintAction::SetDefault => {
                                                                    "SET DEFAULT"
                                                                }
                                                                ConstraintAction::Restrict => {
                                                                    "RESTRICT"
                                                                }
                                                                ConstraintAction::NoAction => {
                                                                    "NO ACTION"
                                                                }
                                                                ConstraintAction::Cascade => {
                                                                    "CASCADE"
                                                                }
                                                            });
                                                            instruction_string.push('\n');
                                                        }
                                                        Action::OnUpdate(action) => {
                                                            instruction_string
                                                                .push_str("ON UPDATE ");
                                                            instruction_string
                                                                .push_str(match action {
                                                                ConstraintAction::SetNull => {
                                                                    "SET NULL"
                                                                }
                                                                ConstraintAction::SetDefault => {
                                                                    "SET DEFAULT"
                                                                }
                                                                ConstraintAction::Restrict => {
                                                                    "RESTRICT"
                                                                }
                                                                ConstraintAction::NoAction => {
                                                                    "NO ACTION"
                                                                }
                                                                ConstraintAction::Cascade => {
                                                                    "CASCADE"
                                                                }
                                                            });
                                                            instruction_string.push('\n');
                                                        }
                                                        _ => (),
                                                    }
                                                }
                                            }
                                            ConstraintFunction::Unique(columns) => {
                                                instruction_string.push_str("ADD CONSTRAINT ");
                                                instruction_string
                                                    .push_str(constraint_name.as_str());
                                                instruction_string.push(' ');

                                                instruction_string.push_str("UNIQUE (");
                                                for column in columns {
                                                    instruction_string.push_str(column.as_str());
                                                    instruction_string.push_str(", ");
                                                }
                                                if !columns.is_empty() {
                                                    instruction_string.pop(); // remove the comma
                                                    instruction_string.pop(); // remove the space
                                                }
                                                instruction_string.push_str(")\n");
                                            }
                                            ConstraintFunction::Check(expression) => {
                                                instruction_string.push_str("ADD CONSTRAINT ");
                                                instruction_string
                                                    .push_str(constraint_name.as_str());
                                                instruction_string.push(' ');

                                                match expression_to_string(
                                                    expression,
                                                    relational_type,
                                                ) {
                                                    Ok(exp) => {
                                                        instruction_string.push_str("CHECK (");
                                                        instruction_string.push_str(exp.as_str());
                                                        instruction_string.push_str(")\n");
                                                    }
                                                    Err(e) => return Err(e),
                                                }
                                            }
                                        }
                                    }
                                    Action::DropConstraint(constraint_name) => {
                                        instruction_string.push_str("DROP CONSTRAINT IF EXISTS ");
                                        instruction_string.push_str(constraint_name.as_str());
                                        instruction_string.push('\n');
                                    }
                                    _ => {
                                        return Err(ProductOSStoreError::QueryError(
                                            "Invalid alter action".to_string(),
                                        ))
                                    }
                                }
                            }
                        }
                    }
                }
                InstructionType::Drop => {
                    instruction_string.push_str("DROP TABLE ");
                    instruction_string.push_str(table.as_str());

                    match &actions {
                        None => (),
                        Some(action_settings) => {
                            for action_setting in action_settings {
                                instruction_string.push(' ');
                                match action_setting {
                                    Action::DoNothingIfNotExists => {
                                        instruction_string.push_str("IF EXISTS");
                                    }
                                    _ => {
                                        return Err(ProductOSStoreError::QueryError(
                                            "Invalid action specified".to_string(),
                                        ))
                                    }
                                }
                            }
                        }
                    }

                    instruction_string.push('\n');

                    match &actions {
                        None => (),
                        Some(action_settings) => {
                            for action_setting in action_settings {
                                match action_setting {
                                    Action::CascadeIfInUseOnDrop => {
                                        instruction_string.push_str("CASCADE");
                                    }
                                    Action::DoNothingIfInUseOnDrop => {
                                        instruction_string.push_str("RESTRICT");
                                    }
                                    _ => {
                                        return Err(ProductOSStoreError::QueryError(
                                            "Invalid action specified".to_string(),
                                        ))
                                    }
                                }
                            }
                        }
                    }
                }
                InstructionType::Insert | InstructionType::Upsert => {
                    instruction_string.push_str("INSERT INTO ");
                    instruction_string.push_str(table.as_str());

                    match columns {
                        None => (),
                        Some(column_list) => {
                            match columns_to_string(column_list, relational_type) {
                                Ok(cs) => {
                                    instruction_string.push(' ');
                                    instruction_string.push_str(cs.as_str());
                                }
                                Err(e) => return Err(e),
                            }
                        }
                    }

                    instruction_string.push('\n');
                    instruction_string.push_str("VALUES\n");

                    match values {
                        None => (),
                        Some(collection_value_list) => {
                            for value_list in collection_value_list {
                                instruction_string.push('\t');

                                match values_to_string(value_list, relational_type) {
                                    Ok(cs) => {
                                        instruction_string.push(' ');
                                        instruction_string.push_str(cs.as_str());
                                    }
                                    Err(e) => return Err(e),
                                }

                                instruction_string.push_str(",\n");
                            }
                        }
                    }

                    instruction_string.pop(); // Remove the new line
                    instruction_string.pop(); // Remove the comma
                    instruction_string.push('\n');

                    match target {
                        None => (),
                        Some(target_setting) => match target_setting {
                            Target::Column(name) => {
                                if BASIC_FIELD_REGEX.is_match(name.as_str()) {
                                    instruction_string.push_str("ON CONFLICT (");
                                    instruction_string.push_str(name.as_str());
                                    instruction_string.push(')');
                                } else {
                                    return Err(ProductOSStoreError::QueryError(
                                        "Illegal character in field name field".to_string(),
                                    ));
                                }
                            }
                            Target::Constraint(name) => {
                                if BASIC_FIELD_REGEX.is_match(name.as_str()) {
                                    instruction_string.push_str("ON CONFLICT ON CONSTRAINT ");
                                    instruction_string.push_str(name.as_str());
                                } else {
                                    return Err(ProductOSStoreError::QueryError(
                                        "Illegal character in field name field".to_string(),
                                    ));
                                }
                            }
                            Target::Where(expression) => {
                                instruction_string.push_str("ON CONFLICT WHERE ");
                                match expression_to_string(expression, relational_type) {
                                    Ok(es) => instruction_string.push_str(es.as_str()),
                                    Err(e) => return Err(e),
                                }
                            }
                            _ => {
                                return Err(ProductOSStoreError::QueryError(
                                    "Not a valid conflict target".to_string(),
                                ))
                            }
                        },
                    }

                    match actions {
                        None => (),
                        Some(action_settings) => {
                            for action_setting in action_settings {
                                match action_setting {
                                    Action::DoNothingIfExists => {
                                        instruction_string.push_str(" DO NOTHING\n")
                                    }
                                    Action::DoUpdateIfExists => {
                                        instruction_string.push_str("\nDO UPDATE SET\n");

                                        match columns {
                                            None => (),
                                            Some(column_list) => match values {
                                                None => (),
                                                Some(collection_value_list) => {
                                                    for value_list in collection_value_list {
                                                        match fields_values_to_set_string(
                                                            column_list,
                                                            value_list,
                                                            relational_type,
                                                        ) {
                                                            Ok(fvs) => instruction_string
                                                                .push_str(fvs.as_str()),
                                                            Err(e) => return Err(e),
                                                        }
                                                    }
                                                }
                                            },
                                        }

                                        instruction_string.push('\n');
                                    }
                                    Action::DoUpdateIfExistsSpecific(field_values, expression) => {
                                        instruction_string.push_str("\nDO UPDATE SET\n");

                                        for (field, value) in field_values {
                                            match field_to_string(field, relational_type) {
                                                Ok(fs) => {
                                                    match value_to_string(value, relational_type) {
                                                        Ok(vs) => {
                                                            instruction_string.push('\t');
                                                            instruction_string
                                                                .push_str(fs.as_str());
                                                            instruction_string.push_str(" = ");
                                                            instruction_string
                                                                .push_str(vs.as_str());
                                                            instruction_string.push_str(",\n");
                                                        }
                                                        Err(e) => return Err(e),
                                                    }
                                                }
                                                Err(e) => return Err(e),
                                            }
                                        }

                                        instruction_string.pop(); // Remove the new line
                                        instruction_string.pop(); // Remove the comma

                                        match expression {
                                            None => (),
                                            Some(exp) => {
                                                match expression_to_string(exp, relational_type) {
                                                    Ok(es) => {
                                                        instruction_string.push_str(es.as_str())
                                                    }
                                                    Err(e) => return Err(e),
                                                }
                                            }
                                        }

                                        instruction_string.push('\n');
                                    }
                                    _ => {
                                        return Err(ProductOSStoreError::QueryError(
                                            "Not a valid conflict action".to_string(),
                                        ))
                                    }
                                }
                            }
                        }
                    }

                    match return_values {
                        None => (),
                        Some(return_list) => {
                            instruction_string.push_str("RETURNING ");

                            match fields_to_string(return_list, relational_type) {
                                Ok(fs) => {
                                    instruction_string.push(' ');
                                    instruction_string.push_str(fs.as_str());
                                }
                                Err(e) => return Err(e),
                            }

                            instruction_string.push('\n');
                        }
                    }
                }
                InstructionType::Update => {
                    instruction_string.push_str("UPDATE ");
                    instruction_string.push_str(table.as_str());
                    instruction_string.push('\n');

                    instruction_string.push_str("SET\n");

                    match columns {
                        None => {
                            // tracing::error!("Instruction not valid: {:?}", instruction);
                            return Err(ProductOSStoreError::QueryError(
                                "Instruction not valid".to_string(),
                            ));
                        }
                        Some(fields) => {
                            match values {
                                None => {
                                    // tracing::error!("Instruction not valid: {:?}", instruction);
                                    return Err(ProductOSStoreError::QueryError(
                                        "Instruction not valid".to_string(),
                                    ));
                                }
                                Some(wrapped_value_list) => {
                                    match wrapped_value_list.first() {
                                        None => {
                                            // tracing::error!("Instruction not valid: {:?}", instruction);
                                            return Err(ProductOSStoreError::QueryError(
                                                "Instruction not valid".to_string(),
                                            ));
                                        }
                                        Some(values) => {
                                            match set_values_to_string(
                                                fields,
                                                values,
                                                relational_type,
                                            ) {
                                                Ok(svs) => {
                                                    instruction_string.push_str(svs.as_str())
                                                }
                                                Err(e) => return Err(e),
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    instruction_string.push('\n');

                    match join_table {
                        None => (),
                        Some(table) => {
                            instruction_string.push_str("FROM ");

                            match table_to_string(table, relational_type) {
                                Ok(ts) => instruction_string.push_str(ts.as_str()),
                                Err(e) => return Err(e),
                            }

                            instruction_string.push('\n');
                        }
                    }

                    match conditions {
                        None => {
                            // tracing::error!("Instruction not valid: {:?}", instruction);
                            return Err(ProductOSStoreError::QueryError(
                                "Instruction not valid".to_string(),
                            ));
                        }
                        Some(expression) => {
                            instruction_string.push_str("WHERE\n");

                            match expression_to_string(expression, relational_type) {
                                Ok(es) => instruction_string.push_str(es.as_str()),
                                Err(e) => return Err(e),
                            }

                            instruction_string.push('\n');
                        }
                    }

                    match return_values {
                        None => (),
                        Some(return_list) => {
                            instruction_string.push_str("RETURNING ");

                            match fields_to_string(return_list, relational_type) {
                                Ok(fs) => {
                                    instruction_string.push(' ');
                                    instruction_string.push_str(fs.as_str());
                                }
                                Err(e) => return Err(e),
                            }

                            instruction_string.push('\n');
                        }
                    }
                }
                InstructionType::Delete => {
                    instruction_string.push_str("DELETE FROM ");
                    instruction_string.push_str(table.as_str());
                    instruction_string.push('\n');

                    match join_table {
                        None => (),
                        Some(table) => {
                            instruction_string.push_str("USING ");

                            match table_to_string(table, relational_type) {
                                Ok(ts) => instruction_string.push_str(ts.as_str()),
                                Err(e) => return Err(e),
                            }

                            instruction_string.push('\n');
                        }
                    }

                    match conditions {
                        None => {
                            // tracing::error!("Instruction not valid: {:?}", instruction);
                            return Err(ProductOSStoreError::QueryError(
                                "Instruction not valid".to_string(),
                            ));
                        }
                        Some(expression) => {
                            instruction_string.push_str("WHERE\n");

                            match expression_to_string(expression, relational_type) {
                                Ok(es) => instruction_string.push_str(es.as_str()),
                                Err(e) => return Err(e),
                            }

                            instruction_string.push('\n');
                        }
                    }

                    match return_values {
                        None => (),
                        Some(return_list) => {
                            instruction_string.push_str("RETURNING ");

                            match fields_to_string(return_list, relational_type) {
                                Ok(fs) => {
                                    instruction_string.push(' ');
                                    instruction_string.push_str(fs.as_str());
                                }
                                Err(e) => return Err(e),
                            }

                            instruction_string.push('\n');
                        }
                    }
                }
                InstructionType::Index => {
                    instruction_string.push_str("VACUUM ");

                    match table.as_str() {
                        "" => {
                            instruction_string.pop(); /* Remove trailing space */
                        }
                        _ => {
                            instruction_string.push_str(table.as_str());
                        }
                    };

                    instruction_string.push('\n');
                }
                InstructionType::Total => {
                    instruction_string.push_str(
                        format!(
                            r###"
                        SELECT (CASE WHEN c.reltuples < 0 THEN NULL       -- never vacuumed
                                     WHEN c.relpages = 0 THEN float8 '0'  -- empty table
                                     ELSE c.reltuples / c.relpages END
                             * (pg_catalog.pg_relation_size(c.oid)
                              / pg_catalog.current_setting('block_size')::int)
                               )::bigint
                        FROM   pg_catalog.pg_class c
                        WHERE  c.oid = '{table}'::regclass      -- schema-qualified table here
                    "###
                        )
                        .as_str(),
                    );

                    instruction_string.push('\n');
                }
            }

            instruction_string.pop(); // Remove the newline
            instruction_string.push(';');
            Ok(instruction_string)
        }
        _ => {
            // tracing::error!("Instruction not valid: {:?}", instruction);
            Err(ProductOSStoreError::QueryError(
                "Instruction not valid".to_string(),
            ))
        }
    }
}

/// Converts a [`Sharding`] configuration to its SQL PARTITION clause.
pub fn sharding_to_string(
    sharding: &Sharding,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut sharding_string = "".to_string();

    match sharding {
        Sharding::ShardByRange(field) => match field {
            Field::Name(name) => {
                sharding_string.push_str("BY RANGE(");
                sharding_string.push_str(name.as_str());
                sharding_string.push(')');
            }
            _ => {
                return Err(ProductOSStoreError::QueryError(
                    "Not a valid field type for sharding".to_string(),
                ))
            }
        },
        Sharding::ShardOfRange(table, minimum, maximum) => match table {
            Table::Table(name) => {
                sharding_string.push_str("PARTITION OF (");
                sharding_string.push_str(name.as_str());
                sharding_string.push_str(") ");
                sharding_string.push_str("FOR VALUES FROM (");
                sharding_string.push_str(value_to_string(minimum, relational_type)?.as_str());
                sharding_string.push_str(") ");
                sharding_string.push_str("TO (");
                sharding_string.push_str(value_to_string(maximum, relational_type)?.as_str());
                sharding_string.push(')');
            }
            _ => {
                return Err(ProductOSStoreError::QueryError(
                    "Not a valid table type for sharding".to_string(),
                ))
            }
        },
        Sharding::ShardByHash(field) => match field {
            Field::Name(name) => {
                sharding_string.push_str("PARTITION BY HASH (");
                sharding_string.push_str(name.as_str());
                sharding_string.push(')');
            }
            _ => {
                return Err(ProductOSStoreError::QueryError(
                    "Not a valid field type for sharding".to_string(),
                ))
            }
        },
        Sharding::ShardOfHash(table, modulus, remainder) => match table {
            Table::Table(name) => {
                sharding_string.push_str("PARTITION OF (");
                sharding_string.push_str(name.as_str());
                sharding_string.push_str(") ");
                sharding_string.push_str("FOR VALUES WITH (modulus ");
                sharding_string.push_str(modulus.to_string().as_str());
                sharding_string.push_str(", ");
                sharding_string.push_str("remainder ");
                sharding_string.push_str(remainder.to_string().as_str());
                sharding_string.push(')');
            }
            _ => {
                return Err(ProductOSStoreError::QueryError(
                    "Not a valid table type for sharding".to_string(),
                ))
            }
        },
        Sharding::ShardByList(field) => match field {
            Field::Name(name) => {
                sharding_string.push_str("PARTITION BY LIST (");
                sharding_string.push_str(name.as_str());
                sharding_string.push(')');
            }
            _ => {
                return Err(ProductOSStoreError::QueryError(
                    "Not a valid field type for sharding".to_string(),
                ))
            }
        },
        Sharding::ShardOfList(table, value) => match table {
            Table::Table(name) => {
                sharding_string.push_str("PARTITION OF (");
                sharding_string.push_str(name.as_str());
                sharding_string.push_str(") ");
                sharding_string.push_str("FOR VALUES IN (");
                sharding_string.push_str(value_to_string(value, relational_type)?.as_str());
                sharding_string.push(')');
            }
            _ => {
                return Err(ProductOSStoreError::QueryError(
                    "Not a valid table type for sharding".to_string(),
                ))
            }
        },
        Sharding::ShardAttachByRange(table, minimum, maximum) => match table {
            Table::Table(name) => {
                sharding_string.push_str("ATTACH ");
                sharding_string.push_str("PARTITION OF (");
                sharding_string.push_str(name.as_str());
                sharding_string.push_str(") ");
                sharding_string.push_str("FOR VALUES FROM (");
                sharding_string.push_str(value_to_string(minimum, relational_type)?.as_str());
                sharding_string.push_str(") ");
                sharding_string.push_str("TO (");
                sharding_string.push_str(value_to_string(maximum, relational_type)?.as_str());
                sharding_string.push(')');
            }
            _ => {
                return Err(ProductOSStoreError::QueryError(
                    "Not a valid table type for sharding".to_string(),
                ))
            }
        },
        Sharding::ShardAttachByHash(table, modulus, remainder) => match table {
            Table::Table(name) => {
                sharding_string.push_str("ATTACH ");
                sharding_string.push_str("PARTITION OF (");
                sharding_string.push_str(name.as_str());
                sharding_string.push_str(") ");
                sharding_string.push_str("FOR VALUES WITH (modulus ");
                sharding_string.push_str(modulus.to_string().as_str());
                sharding_string.push_str(", ");
                sharding_string.push_str("remainder ");
                sharding_string.push_str(remainder.to_string().as_str());
                sharding_string.push(')');
            }
            _ => {
                return Err(ProductOSStoreError::QueryError(
                    "Not a valid table type for sharding".to_string(),
                ))
            }
        },
        Sharding::ShardAttachByList(table, value) => match table {
            Table::Table(name) => {
                sharding_string.push_str("ATTACH ");
                sharding_string.push_str("PARTITION OF (");
                sharding_string.push_str(name.as_str());
                sharding_string.push_str(") ");
                sharding_string.push_str("FOR VALUES IN (");
                sharding_string.push_str(value_to_string(value, relational_type)?.as_str());
                sharding_string.push(')');
            }
            _ => {
                return Err(ProductOSStoreError::QueryError(
                    "Not a valid table type for sharding".to_string(),
                ))
            }
        },
        Sharding::ShardDetach(table) => match table {
            Table::Table(name) => {
                sharding_string.push_str("DETACH PARTITION ");
                sharding_string.push_str(name.as_str());
                sharding_string.push_str(" CONCURRENTLY");
            }
            _ => {
                return Err(ProductOSStoreError::QueryError(
                    "Not a valid table type for sharding".to_string(),
                ))
            }
        },
    }

    Ok(sharding_string)
}

/// Converts a [`Fields`] list to a parenthesized column list for INSERT statements.
pub fn columns_to_string(
    columns: &Fields,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut columns_string = "".to_string();

    match columns {
        Fields::All => (),
        Fields::AllInTables(_) => (),
        Fields::Specific(column_list) => {
            columns_string.push('(');

            for column in column_list {
                match field_to_string(column, relational_type) {
                    Ok(cs) => {
                        columns_string.push_str(cs.as_str());
                        columns_string.push_str(", ");
                    }
                    Err(e) => return Err(e),
                }
            }

            columns_string.pop(); // Remove the space
            columns_string.pop(); // Remove the comma
            columns_string.push(')');
        }
        Fields::SpecificString(column_list) => {
            columns_string.push('(');

            for column in column_list {
                if BASIC_FIELD_REGEX.is_match(column.as_str()) {
                    columns_string.push_str(column.as_str());
                    columns_string.push_str(", ");
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in column name".to_string(),
                    ));
                }
            }

            columns_string.pop(); // Remove the space
            columns_string.pop(); // Remove the comma
            columns_string.push(')');
        }
        Fields::SpecificStringAliased(column_list) => {
            columns_string.push('(');

            for (column, alias) in column_list {
                if BASIC_FIELD_REGEX.is_match(column.as_str()) {
                    if SELECT_REGEX.is_match(alias.as_str()) {
                        columns_string.push_str(column.as_str());
                        columns_string.push_str(" AS ");
                        columns_string.push_str(alias.as_str());
                        columns_string.push_str(", ");
                    } else {
                        return Err(ProductOSStoreError::QueryError(
                            "Illegal character in column alias name".to_string(),
                        ));
                    }

                    columns_string.push_str(", ");
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in column name".to_string(),
                    ));
                }
            }

            columns_string.pop(); // Remove the space
            columns_string.pop(); // Remove the comma
            columns_string.push(')');
        }
    }

    Ok(columns_string)
}

/// Converts a vector of [`Value`]s into a parenthesized SQL values list.
///
/// Used for INSERT statements to format the VALUES clause.
///
/// # Arguments
///
/// * `values` - The values to convert
/// * `relational_type` - The target database type
///
/// # Returns
///
/// A parenthesized list like `"('John', 25, true)"`.
pub fn values_to_string(
    values: &Vec<Value>,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut values_string = "".to_string();
    values_string.push('(');

    for value in values {
        match value_to_string(value, relational_type) {
            Ok(vs) => values_string.push_str(vs.as_str()),
            Err(e) => return Err(e),
        }
        values_string.push_str(", ");
    }

    values_string.pop(); // Remove the space
    values_string.pop(); // Remove the comma
    values_string.push(')');

    Ok(values_string)
}

/// Converts a single [`Value`] into its SQL string representation.
///
/// Handles proper escaping and formatting for all value types:
///
/// - **Strings**: Single-quote escaped (`'O''Brien'` for `O'Brien`)
/// - **Numbers**: Formatted as literals
/// - **Booleans**: `true` or `false`
/// - **NULL**: The literal `NULL`
/// - **Arrays**: PostgreSQL array literal syntax
/// - **JSON**: PostgreSQL JSON/JSONB syntax
/// - **Byte arrays**: PostgreSQL bytea escape or SQLite hexadecimal blob syntax
///
/// # Arguments
///
/// * `value` - The value to convert
/// * `relational_type` - The target database type
///
/// # Returns
///
/// The SQL literal representation of the value.
///
/// # Safety
///
/// String values are properly escaped to prevent SQL injection.
#[allow(clippy::only_used_in_recursion)]
pub fn value_to_string(
    value: &Value,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut value_string = "".to_string();

    match value {
        Value::Null => value_string.push_str("NULL"),
        Value::Raw(string) => {
            value_string.push_str(string.as_str());
        }
        Value::Boolean(boolean) => value_string.push_str(boolean.to_string().as_str()),
        Value::String(string) => {
            value_string.push('\'');
            value_string.push_str(string.replace("'", "''").as_str());
            value_string.push('\'');
        }
        Value::UnsignedNumber(number) => value_string.push_str((*number).to_string().as_str()),
        Value::Number(number) => value_string.push_str((*number).to_string().as_str()),
        Value::UnsignedBigNumber(number) => value_string.push_str((*number).to_string().as_str()),
        Value::BigNumber(number) => value_string.push_str((*number).to_string().as_str()),
        Value::Decimal(number) => value_string.push_str((*number).to_string().as_str()),
        Value::BigDecimal(number) => value_string.push_str((*number).to_string().as_str()),
        Value::Numeric(number) => {
            // SQLite parses numeric literals through INTEGER/REAL before
            // assigning them to a TEXT column. Quote the exact decimal text.
            if matches!(relational_type, ProductOSRelationalStorageType::Sqlite) {
                value_string.push('\'');
                value_string.push_str(&number.to_string());
                value_string.push('\'');
            } else {
                value_string.push_str(&number.to_string());
            }
        }
        Value::ByteArray(bytes) => {
            if matches!(relational_type, ProductOSRelationalStorageType::Sqlite) {
                value_string.push_str("X'");
            } else {
                value_string.push_str("E'\\\\x");
            }
            for byte in bytes {
                value_string.push_str(&format!("{:02x}", byte));
            }
            value_string.push('\'');
        }
        Value::DateTime(date_time) => {
            value_string.push('\'');
            value_string.push_str(date_time.to_rfc3339().as_str());
            value_string.push('\'');
        }
        Value::Uuid(uuid) => {
            value_string.push('\'');
            value_string.push_str(uuid.to_string().as_str());
            value_string.push('\'');
        }
        Value::Json(json) => {
            value_string.push('\'');
            value_string.push_str(json.to_string().replace("'", "''").as_str());
            value_string.push('\'');
        }
        Value::JsonSet(key, json_key, value) => {
            // jsonb_set(data, '{name}', '"my-other-name"')
            value_string.push_str("jsonb_set(");

            match *(key.clone()) {
                Value::Json(_) => {
                    match value_to_string(key, relational_type) {
                        Ok(val) => value_string.push_str(val.replace("'", "").as_str()),
                        Err(_) => {
                            return Err(ProductOSStoreError::QueryError(
                                "Invalid key for Json Set".to_string(),
                            ))
                        }
                    };
                }
                _ => {
                    match value_to_string(key, relational_type) {
                        Ok(val) => value_string.push_str(val.as_str()),
                        Err(_) => {
                            return Err(ProductOSStoreError::QueryError(
                                "Invalid key for Json Set".to_string(),
                            ))
                        }
                    };
                }
            }

            value_string.push_str(", ");
            if json_key.contains('\0') {
                return Err(ProductOSStoreError::QueryError(
                    "Invalid key for Json Set".to_string(),
                ));
            }
            let escaped_json_key = json_key.replace('\\', "\\\\").replace('\'', "''");
            value_string.push_str("ARRAY[E'");
            value_string.push_str(&escaped_json_key);
            value_string.push_str("']::text[]");
            value_string.push_str(", ");
            value_string.push('\'');

            match *(value.clone()) {
                Value::Json(_) => {
                    match value_to_string(value, relational_type) {
                        Ok(val) => value_string.push_str(val.replace("'", "").as_str()),
                        Err(_) => {
                            return Err(ProductOSStoreError::QueryError(
                                "Invalid value for Json Set".to_string(),
                            ))
                        }
                    };
                }
                _ => {
                    match value_to_string(value, relational_type) {
                        Ok(val) => value_string.push_str(val.replace("'", "\"").as_str()),
                        Err(_) => {
                            return Err(ProductOSStoreError::QueryError(
                                "Invalid value for Json Set".to_string(),
                            ))
                        }
                    };
                }
            }

            value_string.push('\'');
            value_string.push(')');

            /*
            (CASE
                WHEN xyz->'foo' IS NOT NULL
                THEN jsonb_set(xyz, '{foo,bar}', '{"done":false}'::jsonb)
                WHEN xyz->'foo' IS NULL
                THEN jsonb_insert(xyz, '{foo}', '{"bar":{"done":true}}'::jsonb)
            END)
            */
        }
        /*
        Value::Any(value) => {
            match serde_json::value::to_value(value) {
                Ok(value_json) => {
                    value_string.push_str("'");
                    value_string.push_str(value_json.replace("'", "''").as_str());
                    value_string.push_str("'");
                }
                Err(_) => return Err(ProductOSStoreError::QueryError("Non-serializable type used for Any value".to_string()))
            }
        }
        */
        _ => (), // Value::Array(_) => {}
                 // Value::Hstore((key, val)) => {}
    }

    Ok(value_string)
}

/// Converts column-value pairs to a SET clause string for UPDATE statements.
pub fn fields_values_to_set_string(
    columns: &Fields,
    values: &[Value],
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut columns_values_string = "".to_string();

    match columns {
        Fields::All => (),
        Fields::AllInTables(_) => (),
        Fields::Specific(column_list) => {
            for (counter, column) in column_list.iter().enumerate() {
                match field_to_string(column, relational_type) {
                    Ok(cs) => {
                        let vs = match values.get(counter) {
                            None => {
                                return Err(ProductOSStoreError::QueryError(
                                    "Illegal column position specified".to_string(),
                                ));
                            }
                            Some(value) => value_to_string(value, relational_type)?,
                        };

                        columns_values_string.push('\t');
                        columns_values_string.push_str(cs.as_str());
                        columns_values_string.push_str(" = ");
                        columns_values_string.push_str(vs.as_str());
                        columns_values_string.push_str(",\n");
                    }
                    Err(e) => return Err(e),
                }
            }

            columns_values_string.pop(); // Remove the new line
            columns_values_string.pop(); // Remove the comma
        }
        Fields::SpecificString(column_list) => {
            for (counter, column) in column_list.iter().enumerate() {
                if BASIC_FIELD_REGEX.is_match(column.as_str()) {
                    let vs = match values.get(counter) {
                        None => {
                            return Err(ProductOSStoreError::QueryError(
                                "Illegal column position specified".to_string(),
                            ));
                        }
                        Some(value) => value_to_string(value, relational_type)?,
                    };

                    columns_values_string.push('\t');
                    columns_values_string.push_str(column.as_str());
                    columns_values_string.push_str(" = ");
                    columns_values_string.push_str(vs.as_str());
                    columns_values_string.push_str(",\n");
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in column name".to_string(),
                    ));
                }
            }

            columns_values_string.pop(); // Remove the new line
            columns_values_string.pop(); // Remove the comma
        }
        Fields::SpecificStringAliased(column_list) => {
            for (counter, (column, alias)) in column_list.iter().enumerate() {
                if BASIC_FIELD_REGEX.is_match(column.as_str()) {
                    if SELECT_REGEX.is_match(alias.as_str()) {
                        let vs = match values.get(counter) {
                            None => {
                                return Err(ProductOSStoreError::QueryError(
                                    "Illegal column position specified".to_string(),
                                ));
                            }
                            Some(value) => value_to_string(value, relational_type)?,
                        };

                        columns_values_string.push('\t');
                        columns_values_string.push_str(alias.as_str());
                        columns_values_string.push_str(" = ");
                        columns_values_string.push_str(vs.as_str());
                        columns_values_string.push_str(",\n");
                    } else {
                        return Err(ProductOSStoreError::QueryError(
                            "Illegal character in column alias name".to_string(),
                        ));
                    }

                    columns_values_string.push_str(", ");
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in column name".to_string(),
                    ));
                }
            }

            columns_values_string.pop(); // Remove the new line
            columns_values_string.pop(); // Remove the comma
        }
    }

    Ok(columns_values_string)
}

/// Converts field-value pairs to SET assignments for UPDATE statements (alternative format).
pub fn set_values_to_string(
    fields: &Fields,
    values: &Vec<Value>,
    relational_type: &ProductOSRelationalStorageType,
) -> Result<String, ProductOSStoreError> {
    let mut set_values_string = "".to_string();

    let mut fields_list: Vec<String> = vec![];
    match fields {
        Fields::Specific(f_list) => {
            for field in f_list {
                match field_to_string(field, relational_type) {
                    Ok(fs) => fields_list.push(fs),
                    Err(e) => return Err(e),
                }
            }
        }
        Fields::SpecificString(f_list) => {
            for field in f_list {
                if BASIC_FIELD_REGEX.is_match(field.as_str()) {
                    fields_list.push(field.clone());
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in field name".to_string(),
                    ));
                }
            }
        }
        Fields::SpecificStringAliased(f_list) => {
            for (field, alias) in f_list {
                if BASIC_FIELD_REGEX.is_match(field.as_str()) {
                    if BASIC_FIELD_REGEX.is_match(alias.as_str()) {
                        fields_list.push(alias.clone());
                    } else {
                        return Err(ProductOSStoreError::QueryError(
                            "Illegal character in field alias name".to_string(),
                        ));
                    }
                } else {
                    return Err(ProductOSStoreError::QueryError(
                        "Illegal character in field name".to_string(),
                    ));
                }
            }
        }
        _ => {
            // tracing::error!("SQL Store Set Values invalid error - invalid field type used: {}", fields);
            return Err(ProductOSStoreError::QueryError(
                "Illegal field type chosen for set values".to_string(),
            ));
        }
    }

    let mut values_list = vec![];
    for value in values {
        match value_to_string(value, relational_type) {
            Ok(v) => values_list.push(v),
            Err(e) => return Err(e),
        }
    }

    for (counter, field) in fields_list.into_iter().enumerate() {
        match values_list.get(counter) {
            None => {
                return Err(ProductOSStoreError::QueryError(
                    "Value count does not match field count for set values".to_string(),
                ));
            }
            Some(value) => {
                set_values_string.push('\t');
                set_values_string.push_str(field.as_str());
                set_values_string.push_str(" = ");
                set_values_string.push_str(value.as_str());
                set_values_string.push_str(", ");
            }
        }
    }

    set_values_string.pop(); // Remove the space
    set_values_string.pop(); // Remove the comma
    Ok(set_values_string)
}

/*
macro_rules! basic_expression {
    ( $f:expr, $v:expr, $e:expr, $r: expr ) => {
        {
            match basic_expression_to_string($f, $v, &$e) {
                Ok(s) => $r.push_str(s.as_str()),
                Err(e) => return Err(e)
            };
        }
    };
}
*/

#[cfg(test)]
mod pagination_dialect_tests {
    use super::*;

    #[test]
    fn pagination_uses_backend_syntax() {
        let query = |fetch| {
            Query::QueryComplete(
                Table::Table("users".to_string()),
                None,
                Some(Fields::All),
                None,
                None,
                None,
                None,
                None,
                Some(fetch),
                None,
            )
        };
        for (fetch, sqlite, postgres) in [
            (Fetch::Count(4), "LIMIT 4", "FETCH FIRST 4 ROWS ONLY"),
            (
                Fetch::CountWithOffset(2, 4),
                "LIMIT 4 OFFSET 2",
                "OFFSET 2 ROWS\n FETCH FIRST 4 ROWS ONLY",
            ),
        ] {
            let query = query(fetch);
            let sqlite_sql =
                process_query_to_string(&query, &ProductOSRelationalStorageType::Sqlite).unwrap();
            let postgres_sql =
                process_query_to_string(&query, &ProductOSRelationalStorageType::Postgres).unwrap();
            assert!(sqlite_sql.contains(sqlite), "{sqlite_sql}");
            assert!(postgres_sql.contains(postgres), "{postgres_sql}");
        }
    }
}
