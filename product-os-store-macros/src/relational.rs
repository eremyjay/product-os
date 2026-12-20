//! Relational database macro implementation.
//!
//! This module contains the core logic for the `ProductOSRelational` derive macro.
//! It processes struct definitions and generates implementations of the
//! `ProductOSRelationalObject` trait.
//!
//! ## Architecture
//!
//! The macro implementation follows these steps:
//! 1. Parse the struct and extract field information
//! 2. Determine the table name (with optional pluralization)
//! 3. Process each field to determine SQL type and constraints
//! 4. Generate token streams for various operations
//! 5. Assemble the final trait implementation
//!
//! ## Type Mapping
//!
//! Rust types are mapped to SQL types as follows:
//! - Primitive integers → SmallInt, Int, or BigInt based on size
//! - Floating point → Real or Precision
//! - Strings → Text
//! - `Vec` with `u8` → ByteA (binary data)
//! - Other `Vec` types → JsonB (serialized)
//! - DateTime → TimestampTZ
//! - Uuid → Uuid
//! - Custom types → JsonB (via serde)

use crate::pluralize::pluralize;
use crate::type_parsing::construct_type;
use quote::{quote, ToTokens};
use syn::{DeriveInput, FieldsNamed, Type};

/// Internal structure for accumulating generated token streams during macro expansion.
///
/// This struct holds the various pieces of generated code that will be assembled
/// into the final trait implementation. Each field represents a different aspect
/// of the generated code:
///
/// - `field_column_tokens`: Field definitions for CREATE TABLE
/// - `field_name_tokens`: Field names for INSERT/UPDATE operations
/// - `field_type_tokens`: Type information for debugging
/// - `field_value_tokens`: Value expressions for INSERT/UPDATE
/// - `value_mapping_tokens`: Code to map database rows to struct fields
struct RelationalTokens {
    field_column_tokens: proc_macro2::TokenStream,
    field_name_tokens: proc_macro2::TokenStream,
    field_type_tokens: proc_macro2::TokenStream,
    field_value_tokens: proc_macro2::TokenStream,
    neutral_mapping_tokens: proc_macro2::TokenStream,
}

impl RelationalTokens {
    /// Creates a new `RelationalTokens` with empty token streams.
    fn new() -> Self {
        RelationalTokens {
            field_column_tokens: quote! {},
            field_name_tokens: quote! {},
            field_type_tokens: quote! {},
            field_value_tokens: quote! {},
            neutral_mapping_tokens: quote! {},
        }
    }
}

/// Main implementation function for the `ProductOSRelational` derive macro.
///
/// Steps:
/// 1. Extracts the struct name and determines the table name
/// 2. Checks for the `do_not_pluralize` attribute
/// 3. Processes each field to generate SQL mappings
/// 4. Generates the complete `ProductOSRelationalObject` trait implementation
///
/// # Arguments
///
/// * `ast` - The parsed derive input representing the struct
///
/// # Returns
///
/// A `TokenStream` containing the generated trait implementation
///
/// # Panics
///
/// Panics if the macro is applied to something other than a struct
pub fn impl_relational_macro(ast: &DeriveInput) -> proc_macro::TokenStream {
    let struct_name = &ast.ident;

    let mut do_not_pluralize = false;
    for attribute in &ast.attrs {
        match attribute.path().get_ident() {
            None => (),
            Some(attr) => {
                if *attr == "do_not_pluralize" {
                    do_not_pluralize = true
                }
            }
        }
    }

    let table_name = match do_not_pluralize {
        true => struct_name.to_string(),
        false => pluralize(&struct_name.to_string()),
    };

    let mut relational_tokens = RelationalTokens::new();

    match &ast.data {
        syn::Data::Struct(struct_data) => {
            if let syn::Fields::Named(fields) = &struct_data.fields {
                relational_tokens = struct_fields_to_relational_fields(fields);
            }

            let field_column_tokens = relational_tokens.field_column_tokens;
            let field_name_tokens = relational_tokens.field_name_tokens;
            let field_type_tokens = relational_tokens.field_type_tokens;
            let field_value_tokens = relational_tokens.field_value_tokens;
            let neutral_mapping_tokens = relational_tokens.neutral_mapping_tokens;

            let gen = quote! {
                impl product_os_store::ProductOSRelationalObject for #struct_name {
                    fn relational_create(&self, target: Option<product_os_store::Target>, actions: Option<Vec<product_os_store::Action>>, sharding: Option<product_os_store::Sharding>) -> product_os_store::Instruction {
                        let mut field_columns: Vec<product_os_store::Field> = Vec::new();
                        #field_column_tokens

                        let create = product_os_store::Instruction::Create(
                            #table_name.to_string(),
                            Some(product_os_store::Fields::Specific(field_columns)),
                            target,
                            actions,
                            None,
                            sharding
                        );

                        create
                    }

                    fn relational_alter(&self, action: Option<product_os_store::Action>, sharding: Option<product_os_store::Sharding>) -> product_os_store::Instruction {
                        let mut field_columns: Vec<product_os_store::Field> = Vec::new();
                        #field_column_tokens

                        let alter = product_os_store::Instruction::Alter(
                            #table_name.to_string(),
                            action,
                            sharding
                        );

                        alter
                    }

                    fn relational_drop(&self, action: Option<product_os_store::Action>) -> product_os_store::Instruction {
                        let mut field_columns: Vec<product_os_store::Field> = Vec::new();
                        #field_column_tokens

                        let drop = product_os_store::Instruction::Drop(
                            #table_name.to_string(),
                            action
                        );

                        drop
                    }

                    fn relational_query_basic(fields: product_os_store::Fields, conditions: Option<product_os_store::Expression>) -> product_os_store::Query {
                        let query = product_os_store::Query::QueryComplete(
                            product_os_store::Table::Table(#table_name.to_string()), // table
                            None, // join
                            Some(fields), // fields
                            None, // distinct
                            conditions, // where conditions
                            None, // group_by, PostgreSQL evaluates the GROUP BY clause after the FROM and WHERE clauses and before the HAVING SELECT, DISTINCT, ORDER BY and LIMIT/FETCH clauses
                            None, // having, PostgreSQL evaluates the HAVING clause after the FROM, WHERE, GROUP BY, and before the SELECT, DISTINCT, ORDER BY and LIMIT/FETCH clauses
                            None, // sort_by
                            None, // fetch
                            None // Into -> temporary/permanent table name creation
                        );

                        query
                    }

                    fn relational_query(fields: product_os_store::Fields,
                                        conditions: Option<product_os_store::Expression>,
                                        group_by: Option<Vec<String>>,
                                        sort_by: Option<Vec<(String, product_os_store::SortOrder)>>,
                                        fetch: Option<product_os_store::Fetch>) -> product_os_store::Query {
                        let query = product_os_store::Query::QueryComplete(
                            product_os_store::Table::Table(#table_name.to_string()), // table
                            None, // join
                            Some(fields), // fields
                            None, // distinct
                            conditions, // where conditions
                            group_by, // group_by, PostgreSQL evaluates the GROUP BY clause after the FROM and WHERE clauses and before the HAVING SELECT, DISTINCT, ORDER BY and LIMIT/FETCH clauses
                            None, // having, PostgreSQL evaluates the HAVING clause after the FROM, WHERE, GROUP BY, and before the SELECT, DISTINCT, ORDER BY and LIMIT/FETCH clauses
                            sort_by, // sort_by
                            fetch, // fetch
                            None // Into -> temporary/permanent table name creation
                        );

                        query
                    }


                    fn relational_query_advanced(fields: product_os_store::Fields,
                                        join: Option<product_os_store::Join>,
                                        conditions: Option<product_os_store::Expression>,
                                        group_by: Option<Vec<String>>,
                                        sort_by: Option<Vec<(String, product_os_store::SortOrder)>>,
                                        fetch: Option<product_os_store::Fetch>) -> product_os_store::Query {
                        let query = product_os_store::Query::QueryComplete(
                            product_os_store::Table::Table(#table_name.to_string()), // table
                            join, // join
                            Some(fields), // fields
                            None, // distinct
                            conditions, // where conditions
                            group_by, // group_by, PostgreSQL evaluates the GROUP BY clause after the FROM and WHERE clauses and before the HAVING SELECT, DISTINCT, ORDER BY and LIMIT/FETCH clauses
                            None, // having, PostgreSQL evaluates the HAVING clause after the FROM, WHERE, GROUP BY, and before the SELECT, DISTINCT, ORDER BY and LIMIT/FETCH clauses
                            sort_by, // sort_by
                            fetch, // fetch
                            None // Into -> temporary/permanent table name creation
                        );

                        query
                    }


                    fn relational_query_all() -> product_os_store::Query {
                        let query_all = product_os_store::Query::QueryBasic(
                            product_os_store::Fields::All,
                            product_os_store::Table::Table(#table_name.to_string())
                        );

                        query_all
                    }

                    fn relational_insert(&self) -> product_os_store::Instruction {
                        let mut field_names: Vec<String> = Vec::new();
                        #field_name_tokens

                        let mut field_values: Vec<product_os_store::Value> = Vec::new();
                        #field_value_tokens

                        let insert = product_os_store::Instruction::Insert(
                            #table_name.to_string(),
                            product_os_store::Fields::SpecificString(field_names),
                            field_values,
                            None
                        );

                        insert
                    }

                    fn relational_update(&self, conditions: product_os_store::Expression, join: Option<product_os_store::Table>) -> product_os_store::Instruction {
                        let mut field_names: Vec<String> = Vec::new();
                        #field_name_tokens

                        let mut field_values: Vec<product_os_store::Value> = Vec::new();
                        #field_value_tokens

                        let update = product_os_store::Instruction::Update(
                            #table_name.to_string(),
                            product_os_store::Fields::SpecificString(field_names),
                            field_values,
                            join,
                            conditions,
                            None
                        );

                        update
                    }

                    fn relational_update_custom(fields: product_os_store::Fields, field_values: Vec<product_os_store::Value>,
                                                conditions: product_os_store::Expression, join: Option<product_os_store::Table>) -> product_os_store::Instruction {
                        let update = product_os_store::Instruction::Update(
                            #table_name.to_string(),
                            fields,
                            field_values,
                            join,
                            conditions,
                            None
                        );

                        update
                    }

                    fn relational_delete(conditions: product_os_store::Expression, join: Option<product_os_store::Table>) -> product_os_store::Instruction {
                        let delete = product_os_store::Instruction::Delete(
                            #table_name.to_string(),
                            join,
                            conditions,
                            None
                        );

                        delete
                    }

                    fn relational_upsert(&self, target: product_os_store::Target, action: product_os_store::Action) -> product_os_store::Instruction {
                        let mut field_names: Vec<String> = Vec::new();
                        #field_name_tokens

                        let mut field_values: Vec<product_os_store::Value> = Vec::new();
                        #field_value_tokens

                        let upsert = product_os_store::Instruction::Upsert(
                            #table_name.to_string(),
                            product_os_store::Fields::SpecificString(field_names),
                            field_values,
                            None,
                            target,
                            action,
                        );

                        upsert
                    }

                    fn relational_test(&self) {
                        let mut field_columns: Vec<product_os_store::Field> = Vec::new();
                        #field_column_tokens

                        let mut field_names: Vec<String> = Vec::new();
                        #field_name_tokens

                        let mut field_types: Vec<String> = Vec::new();
                        #field_type_tokens

                        let mut field_values = Vec::new();
                        #field_value_tokens

                        println!("Hello, Macro! My name is {}!", stringify!(#struct_name));
                        println!("Struct {} with the following columns: {:?}", #table_name, field_columns);
                        println!("Struct {} with the following attributes: {:?}", #table_name, field_names);
                        println!("Struct {} with the following attribute types: {:?}", #table_name, field_types);
                        println!("Struct {} with the following values: {:?}", #table_name, field_values);
                    }
                }

                impl product_os_store::FromStoreRow for #struct_name {
                    fn from_store_row(row: &product_os_store::Row) -> Result<Self, product_os_store::ProductOSStoreError> {
                        let mut value = Self::default();
                        #neutral_mapping_tokens
                        Ok(value)
                    }
                }
            };

            gen.into()
        }
        _ => panic!("`to_relational_object` has to be used with structs "),
    }
}

/// Processes struct fields and generates relational mapping code.
///
/// Iterates through all named fields in a struct and:
/// 1. Determines the SQL data type for each field
/// 2. Extracts constraint attributes (primary_key, foreign_key, etc.)
/// 3. Generates code for field-to-column mappings
/// 4. Generates code for value extraction and insertion
/// 5. Handles Option types for nullable fields
/// 6. Skips special fields (_id, _identity)
///
/// # Arguments
///
/// * `fields` - The named fields from the struct
///
/// # Returns
///
/// A `RelationalTokens` struct containing all generated code fragments
///
/// # Type Mapping
///
/// Each Rust type is mapped to an appropriate SQL type:
/// - `bool` → Boolean
/// - `String` → Text
/// - Integer types → SmallInt, Int, or BigInt
/// - Float types → Real or Precision  
/// - `Vec<u8>` → ByteA
/// - `Vec` of other types → JsonB
/// - `DateTime` with Utc → TimestampTZ
/// - `Uuid` → Uuid
/// - `serde_json::Value` → JsonB
/// - Custom types → JsonB (serialized)
fn struct_fields_to_relational_fields(fields: &FieldsNamed) -> RelationalTokens {
    let mut relational_tokens = RelationalTokens::new();

    for field in &fields.named {
        let field_name = &field.ident;
        let mut skip_field = false;

        let field_attributes = &field.attrs;

        let mut field_name_string = match field_name {
            None => panic!("Problem with field review"),
            Some(field_name) => field_name.to_string(),
        };

        match field_name_string.as_str() {
            "_id" | "_identity" => skip_field = true, // Skip adding internal identity fields
            _ => (),
        };

        let field_type = &field.ty;

        if !skip_field {
            relational_tokens
                .neutral_mapping_tokens
                .extend(neutral_mapping_for_field(
                    field_name.as_ref().expect("named field"),
                    field_type,
                ));
            let (base_type, mut type_strings) = construct_type(field);
            let (base_sub2_type_string, _full_sub2_type_string) = match type_strings.len() {
                3 => type_strings.remove(2),
                _ => ("".to_string(), "".to_string()),
            };
            let (mut base_sub_type_string, full_sub_type_string) = match type_strings.len() {
                2 => type_strings.remove(1),
                _ => ("".to_string(), "".to_string()),
            };
            let (mut base_type_string, full_type_string) = type_strings.remove(0);

            match field_type {
                Type::Path(_) => {
                    let mut constraints = quote! { let mut constraints_vector = vec!(); };

                    let mut option = false;
                    let mut not_null = false;
                    let mut always_identity = false;

                    for attribute in field_attributes {
                        match attribute.path().get_ident() {
                            None => (),
                            Some(attr) => match attr.to_string().as_str() {
                                "primary_key" => {
                                    constraints.extend(quote! { constraints_vector.push(product_os_store::Constraint::PrimaryKey); });
                                }
                                "foreign_key" => {
                                    constraints.extend(quote! { constraints_vector.push(product_os_store::Constraint::ForeignKey); });
                                }
                                "not_null" => {
                                    constraints.extend(quote! { constraints_vector.push(product_os_store::Constraint::NotNull); });
                                    not_null = true;
                                }
                                "unique" => {
                                    constraints.extend(quote! { constraints_vector.push(product_os_store::Constraint::Unique); });
                                }
                                "always_identity" => {
                                    constraints.extend(quote! { constraints_vector.push(product_os_store::Constraint::AlwaysIdentity); });
                                    always_identity = true;
                                }
                                "default_identity" => {
                                    constraints.extend(quote! { constraints_vector.push(product_os_store::Constraint::DefaultIdentity); });
                                }
                                _ => {}
                            },
                        }
                    }

                    match base_type_string.as_str() {
                        "Option" | "std::option::Option" => {
                            if not_null {
                                panic!(
                                    "Option not allowed - field must be not null: {}",
                                    field_name_string
                                );
                            }

                            base_type_string = base_sub_type_string.to_string();
                            base_sub_type_string = base_sub2_type_string.to_string();

                            option = true;

                            relational_tokens.field_type_tokens.extend(
                                quote! { field_types.push(#full_sub_type_string.to_string()); },
                            );
                        }
                        _ => {
                            relational_tokens.field_type_tokens.extend(
                                quote! { field_types.push(#full_type_string.to_string()); },
                            );

                            constraints.extend(quote! { constraints_vector.push(product_os_store::Constraint::NotNull); });
                        }
                    }
                    relational_tokens
                        .field_column_tokens
                        .extend(quote! { #constraints });

                    field_name_string = match field_name {
                        None => panic!("Problem with field name building"),
                        Some(field_name) => field_name.to_string(),
                    };

                    if !always_identity {
                        relational_tokens
                            .field_name_tokens
                            .extend(quote! { field_names.push(#field_name_string.to_string()); });
                    }

                    let mut field_mapping_type = quote! {};
                    let mut field_mapping_default = quote! {};
                    let mut field_mapping_value = quote! {};

                    match base_type_string.as_str() {
                        "bool" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::Boolean,
                                        constraints_vector
                                    ));
                                },
                            );

                            field_mapping_type.extend(quote! { bool });

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::Boolean(v)),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::Boolean(self.#field_name)); });

                                    field_mapping_value.extend(quote! { v });
                                    field_mapping_default.extend(quote! { false });
                                }
                            }
                        }
                        "std::string::String" | "String" | "&str" | "str" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::Text,
                                        constraints_vector
                                    ));
                                },
                            );

                            match base_type_string.as_str() {
                                "std::string::String" => {
                                    field_mapping_type.extend(quote! { std::string::String })
                                }
                                "String" => field_mapping_type.extend(quote! { String }),
                                "&str" => field_mapping_type.extend(quote! { &str }),
                                "str" => field_mapping_type.extend(quote! { str }),
                                _ => panic!("Types do not match for String"),
                            }

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name.clone() {
                                            Some(v) => field_values.push(product_os_store::Value::String(v)),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v.clone()) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::String(self.#field_name.clone())); });

                                    field_mapping_value.extend(quote! { v.clone() });
                                    match base_type_string.as_str() {
                                        "std::string::String" | "String" => {
                                            field_mapping_default.extend(quote! { "".to_string() })
                                        }
                                        "&str" | "str" => {
                                            field_mapping_default.extend(quote! { "" })
                                        }
                                        _ => panic!("Types do not match for String"),
                                    }
                                }
                            }
                        }
                        "u8" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::SmallInt,
                                        constraints_vector
                                    ));
                                },
                            );

                            field_mapping_type.extend(quote! { i16 });

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::UnsignedNumber(u32::from(v))),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::UnsignedNumber(u32::from(self.#field_name))); });

                                    field_mapping_value.extend(quote! { v });
                                    field_mapping_default.extend(quote! { 0 });
                                }
                            }
                        }
                        "u16" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::Int,
                                        constraints_vector
                                    ));
                                },
                            );

                            field_mapping_type.extend(quote! { i32 });

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::UnsignedNumber(v as u32)),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::UnsignedNumber(u32::from(self.#field_name))); });

                                    field_mapping_value.extend(quote! { v });
                                    field_mapping_default.extend(quote! { 0 });
                                }
                            }
                        }
                        "u32" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::BigInt,
                                        constraints_vector
                                    ));
                                },
                            );

                            field_mapping_type.extend(quote! { i64 });

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::UnsignedNumber(v as u32)),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::UnsignedNumber(self.#field_name)); });

                                    field_mapping_value.extend(quote! { v });
                                    field_mapping_default.extend(quote! { 0 });
                                }
                            }
                        }
                        "i8" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::Char,
                                        constraints_vector
                                    ));
                                },
                            );

                            field_mapping_type.extend(quote! { i8 });

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::Number(i32::from(v))),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::Number(i32::from(self.#field_name))); });

                                    field_mapping_value.extend(quote! { v });
                                    field_mapping_default.extend(quote! { 0 });
                                }
                            }
                        }
                        "i16" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::SmallInt,
                                        constraints_vector
                                    ));
                                },
                            );

                            field_mapping_type.extend(quote! { i16 });

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::Number(i32::from(v))),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::Number(i32::from(self.#field_name))); });

                                    field_mapping_value.extend(quote! { v });
                                    field_mapping_default.extend(quote! { 0 });
                                }
                            }
                        }
                        "i32" | "isize" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::Int,
                                        constraints_vector
                                    ));
                                },
                            );

                            match base_type_string.as_str() {
                                "i32" => field_mapping_type.extend(quote! { i32 }),
                                "isize" => field_mapping_type.extend(quote! { isize }),
                                _ => panic!("Types do not match for integer"),
                            }

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::Number(i32::from(v))),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::Number(i32::from(self.#field_name))); });

                                    field_mapping_value.extend(quote! { v });
                                    field_mapping_default.extend(quote! { 0 });
                                }
                            }
                        }
                        "i64" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::BigInt,
                                        constraints_vector
                                    ));
                                },
                            );

                            field_mapping_type.extend(quote! { i64 });

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::BigNumber(i128::from(v))),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::BigNumber(i128::from(self.#field_name))); });

                                    field_mapping_value.extend(quote! { v });
                                    field_mapping_default.extend(quote! { 0 });
                                }
                            }
                        }
                        name if name == "BigDecimal" || name.ends_with("::BigDecimal") => {
                            relational_tokens.field_column_tokens.extend(quote! {
                                field_columns.push(product_os_store::Field::NewColumn(
                                    #field_name_string.to_string(),
                                    product_os_store::DataType::NumericUnbounded,
                                    constraints_vector
                                ));
                            });
                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name.clone() {
                                            Some(v) => field_values.push(product_os_store::Value::Numeric(v)),
                                            None => field_values.push(product_os_store::Value::Null),
                                        }
                                    });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        field_values.push(product_os_store::Value::Numeric(self.#field_name.clone()));
                                    });
                                }
                            }
                        }
                        "f32" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::Real,
                                        constraints_vector
                                    ));
                                },
                            );

                            field_mapping_type.extend(quote! { f32 });

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::Decimal(f32::from(v))),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::Decimal(f32::from(self.#field_name))); });

                                    field_mapping_value.extend(quote! { v });
                                    field_mapping_default.extend(quote! { 0.0 });
                                }
                            }
                        }
                        "f64" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::Precision,
                                        constraints_vector
                                    ));
                                },
                            );

                            field_mapping_type.extend(quote! { f64 });

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::BigDecimal(f64::from(v))),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::BigDecimal(f64::from(self.#field_name))); });

                                    field_mapping_value.extend(quote! { v });
                                    field_mapping_default.extend(quote! { 0.0 });
                                }
                            }
                        }
                        "Vec" => {
                            match base_sub_type_string.as_str() {
                                "u8" => {
                                    relational_tokens.field_column_tokens.extend(quote! { field_columns.push(product_os_store::Field::NewColumn(
                                            #field_name_string.to_string(),
                                            product_os_store::DataType::ByteA,
                                            constraints_vector
                                        ));
                                    });

                                    field_mapping_type.extend(quote! { Vec<u8> });

                                    if !always_identity {
                                        if option {
                                            relational_tokens.field_value_tokens.extend(quote! {
                                                match self.#field_name.clone() {
                                                    Some(v) => field_values.push(product_os_store::Value::ByteArray(v)),
                                                    None => field_values.push(product_os_store::Value::Null)
                                                };
                                            });

                                            field_mapping_value.extend(quote! { Some(v) });
                                            field_mapping_default.extend(quote! { None });
                                        } else {
                                            relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::ByteArray(self.#field_name.clone())); });

                                            field_mapping_value.extend(quote! { v });
                                            field_mapping_default.extend(quote! { vec!() });
                                        }
                                    }
                                }
                                _ => {
                                    relational_tokens.field_column_tokens.extend(quote! { field_columns.push(product_os_store::Field::NewColumn(
                                            #field_name_string.to_string(),
                                            product_os_store::DataType::JsonB,
                                            constraints_vector
                                        ));
                                    });

                                    field.ty.to_tokens(&mut field_mapping_type);
                                    let base_field_mapping_type = base_type;

                                    if !always_identity {
                                        if option {
                                            relational_tokens.field_value_tokens.extend(quote! {
                                                match self.#field_name.clone() {
                                                    Some(v) => match serde_json::value::to_value(v) {
                                                        Ok(vj) => field_values.push(product_os_store::Value::Json(vj)),
                                                        Err(e) => panic!("Error converting json")
                                                    },
                                                    None => field_values.push(product_os_store::Value::Null)
                                                };
                                            });

                                            field_mapping_value.extend(quote! {
                                                match serde_json::value::from_value(v) {
                                                    Ok(rv) => Some(rv),
                                                    Err(e) => panic!("Value cannot be converted as not json deserializable")
                                                }
                                            });

                                            field_mapping_default.extend(quote! { None });
                                        } else {
                                            relational_tokens.field_value_tokens.extend(quote! {
                                                match serde_json::value::to_value(self.#field_name.clone()) {
                                                    Ok(v) => field_values.push(product_os_store::Value::Json(v)),
                                                    Err(e) => panic!("Error converting json")
                                                };
                                            });

                                            field_mapping_value.extend(quote! {
                                                match serde_json::value::from_value(v) {
                                                    Ok(rv) => rv,
                                                    Err(e) => panic!("Value cannot be converted as not json deserializable")
                                                }
                                            });

                                            field_mapping_default.extend(
                                                quote! { #base_field_mapping_type::default() },
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        "chrono::DateTime" | "DateTime" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::TimestampTZ,
                                        constraints_vector
                                    ));
                                },
                            );

                            match base_type_string.as_str() {
                                "chrono::DateTime" => {
                                    field_mapping_type.extend(quote! { chrono::DateTime<Utc> })
                                }
                                "DateTime" => field_mapping_type.extend(quote! { DateTime<Utc> }),
                                _ => panic!("Types do not match for DateTime"),
                            }

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::DateTime(product_os_store::chrono::DateTime::<product_os_store::chrono::Utc>::from_utc(product_os_store::chrono::NaiveDateTime::from_timestamp(v.timestamp(), v.timestamp_subsec_nanos()), product_os_store::chrono::Utc))),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(chrono::DateTime::<chrono::Utc>::from_utc(chrono::NaiveDateTime::from_timestamp(v.timestamp(), v.timestamp_subsec_nanos()), chrono::Utc)) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::DateTime(product_os_store::chrono::DateTime::<product_os_store::chrono::Utc>::from_utc(product_os_store::chrono::NaiveDateTime::from_timestamp(self.#field_name.timestamp(), self.#field_name.timestamp_subsec_nanos()), product_os_store::chrono::Utc))); });

                                    field_mapping_value.extend(quote! { chrono::DateTime::<chrono::Utc>::from_utc(chrono::NaiveDateTime::from_timestamp(v.timestamp(), v.timestamp_subsec_nanos()), chrono::Utc) });
                                    field_mapping_default.extend(quote! { chrono::Utc::now() });
                                }
                            }
                        }
                        "uuid::Uuid" | "Uuid" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::Uuid,
                                        constraints_vector
                                    ));
                                },
                            );

                            match base_type_string.as_str() {
                                "uuid::Uuid" => field_mapping_type.extend(quote! { uuid::Uuid }),
                                "Uuid" => field_mapping_type.extend(quote! { uuid::Uuid }),
                                _ => panic!("Types do not match for uuid"),
                            }

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name {
                                            Some(v) => field_values.push(product_os_store::Value::Uuid(uuid::Uuid::from_slice(v.as_bytes()).unwrap())),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(#field_mapping_type::from_slice(v.as_bytes()).unwrap()) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::Uuid(uuid::Uuid::from_slice(self.#field_name.as_bytes()).unwrap())); });

                                    field_mapping_value.extend(quote! { #field_mapping_type::from_slice(v.as_bytes()).unwrap() });
                                    field_mapping_default.extend(quote! { uuid::Uuid::default() });
                                }
                            } else {
                            }
                        }
                        "serde_json::Value"
                        | "Value"
                        | "serde_json::value::RawValue"
                        | "value::RawValue"
                        | "RawValue" => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                        #field_name_string.to_string(),
                                        product_os_store::DataType::JsonB,
                                        constraints_vector
                                    ));
                                },
                            );

                            match base_type_string.as_str() {
                                "serde_json::Value" => {
                                    field_mapping_type.extend(quote! { serde_json::Value })
                                }
                                "Value" => field_mapping_type.extend(quote! { Value }),
                                "serde_json::value::RawValue" => field_mapping_type
                                    .extend(quote! { serde_json::value::RawValue }),
                                "value::RawValue" => {
                                    field_mapping_type.extend(quote! { value::RawValue })
                                }
                                "RawValue" => field_mapping_type.extend(quote! { RawValue }),
                                _ => panic!("Types do not match for json"),
                            }

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name.clone() {
                                            Some(v) => field_values.push(product_os_store::Value::Json(v)),
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! { Some(v) });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! { field_values.push(product_os_store::Value::Json(self.#field_name.clone())); });

                                    field_mapping_value.extend(quote! { v });
                                    match base_type_string.as_str() {
                                        "serde_json::Value" | "Value" => field_mapping_default
                                            .extend(quote! { serde_json::Value::Null }),
                                        "serde_json::value::RawValue"
                                        | "value::RawValue"
                                        | "RawValue" => field_mapping_default.extend(
                                            quote! { serde_json::value::RawValue::from_string("") },
                                        ),
                                        _ => panic!("Types do not match for json"),
                                    }
                                }
                            }
                        }
                        _ => {
                            relational_tokens.field_column_tokens.extend(
                                quote! { field_columns.push(product_os_store::Field::NewColumn(
                                    #field_name_string.to_string(),
                                    product_os_store::DataType::JsonB,
                                    constraints_vector
                                )); },
                            );

                            field.ty.to_tokens(&mut field_mapping_type);
                            let base_field_mapping_type = base_type;

                            if !always_identity {
                                if option {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match self.#field_name.clone() {
                                            Some(v) => match serde_json::value::to_value(v) {
                                                Ok(vj) => field_values.push(product_os_store::Value::Json(vj)),
                                                Err(e) => panic!("Error converting json")
                                            },
                                            None => field_values.push(product_os_store::Value::Null)
                                        };
                                    });

                                    field_mapping_value.extend(quote! {
                                        match serde_json::value::from_value(v) {
                                            Ok(rv) => Some(rv),
                                            Err(e) => panic!("Value cannot be converted as not json deserializable")
                                        }
                                    });
                                    field_mapping_default.extend(quote! { None });
                                } else {
                                    relational_tokens.field_value_tokens.extend(quote! {
                                        match serde_json::value::to_value(self.#field_name.clone()) {
                                            Ok(v) => field_values.push(product_os_store::Value::Json(v)),
                                            Err(e) => panic!("Error converting json")
                                        };
                                    });

                                    field_mapping_value.extend(quote! {
                                        match serde_json::value::from_value(v) {
                                            Ok(rv) => rv,
                                            Err(e) => panic!("Value cannot be converted as not json deserializable")
                                        }
                                    });
                                    field_mapping_default
                                        .extend(quote! { #base_field_mapping_type::default() });
                                }
                            }
                        }
                    }
                }
                _ => {
                    let type_str = field_type.to_token_stream().to_string();
                    panic!(
                        "Type not handled for field `{}`: {}",
                        field_name_string, type_str
                    )
                }
            }
        }
    }

    relational_tokens
}

/// Generates the driver-neutral object mapper used by `FromStoreRow`.
///
/// Simple Store values use `FromDbValue`; JSON-backed fields (custom structs and
/// non-byte vectors) use `Row::get_json`. A column omitted from a partial SELECT
/// keeps its type's default value, while a present column with an invalid value
/// returns the Store conversion error instead of silently discarding it.
fn neutral_mapping_for_field(
    field_name: &syn::Ident,
    field_type: &Type,
) -> proc_macro2::TokenStream {
    let column = field_name.to_string();
    let type_name = field_type.to_token_stream().to_string().replace(' ', "");
    let direct = [
        "bool",
        "String",
        "std::string::String",
        "i8",
        "i16",
        "i32",
        "i64",
        "i128",
        "u8",
        "u16",
        "u32",
        "u64",
        "u128",
        "f32",
        "f64",
    ];
    let optional_direct = direct.iter().any(|name| {
        type_name == format!("Option<{name}>")
            || type_name == format!("std::option::Option<{name}>")
    });
    let direct_type = direct.iter().any(|name| type_name == *name)
        || is_decimal_type(field_type)
        || type_name.contains("DateTime")
        || type_name.contains("Uuid")
        || type_name == "serde_json::Value"
        || type_name == "Vec<u8>"
        || optional_direct
        || type_name.contains("Option<DateTime")
        || type_name.contains("Option<Uuid")
        || type_name.contains("Option<Vec<u8>>");
    if direct_type {
        quote! {
            if row.value(#column).is_some() {
                value.#field_name = row.get::<#field_type>(#column)?;
            }
        }
    } else {
        quote! {
            if row.value(#column).is_some() {
                value.#field_name = row.get_json::<#field_type>(#column)?;
            }
        }
    }
}

fn is_decimal_type(ty: &Type) -> bool {
    let Type::Path(path) = ty else { return false };
    let Some(segment) = path.path.segments.last() else { return false };
    if segment.ident == "BigDecimal" {
        return true;
    }
    if segment.ident == "Option" {
        if let syn::PathArguments::AngleBracketed(args) = &segment.arguments {
            return args.args.iter().any(|arg| {
                matches!(arg, syn::GenericArgument::Type(inner) if is_decimal_type(inner))
            });
        }
    }
    false
}
