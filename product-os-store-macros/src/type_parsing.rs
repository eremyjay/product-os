//! Type parsing utilities for analyzing Rust field types.
//!
//! This module handles the extraction and analysis of type information from struct fields,
//! including support for nested generic types like `Option<Vec<String>>`.

use quote::ToTokens;
use syn::{GenericArgument, PathArguments, Type};

/// Constructs type information from a struct field.
///
/// Extracts both the base type and a hierarchy of type strings
/// for nested generic types (e.g., `Option` wrapping `Vec` wrapping `String`).
///
/// # Arguments
///
/// * `field` - The field to analyze
///
/// # Returns
///
/// A tuple containing:
/// - Base type as a token stream
/// - Vector of (base_type_string, full_type_string) tuples for each nesting level
///
/// # Example
///
/// For a type like `Option` of `Vec` of `String`:
/// - Level 0: ("Option", "Option")
/// - Level 1: ("Vec", "Vec")
/// - Level 2: ("String", "String")
pub(crate) fn construct_type(
    field: &syn::Field,
) -> (proc_macro2::TokenStream, Vec<(String, String)>) {
    let mut type_strings = vec![];
    let mut base_type = proc_macro2::TokenStream::new();

    match &field.ty {
        Type::Path(type_path) => {
            let full_type_path = &type_path.path;
            let type_segments = &full_type_path.segments;
            let drop_last_colons = true;

            let segments_length = type_segments.len();
            for (i, segment) in type_segments.iter().enumerate() {
                let mut ident = proc_macro2::TokenStream::new();
                segment.ident.to_tokens(&mut ident);
                base_type.extend(ident);
                if i + 1 < segments_length {
                    base_type.extend(quote::quote!(::));
                }
            }

            type_strings =
                construct_type_from_path(0, type_strings, type_segments, drop_last_colons);
        }
        Type::Array(_) => {}
        Type::BareFn(_) => {}
        Type::Group(_) => {}
        Type::ImplTrait(_) => {}
        Type::Infer(_) => {}
        Type::Macro(_) => {}
        Type::Never(_) => {}
        Type::Paren(_) => {}
        Type::Ptr(_) => {}
        Type::Reference(_) => {}
        Type::Slice(_) => {}
        Type::TraitObject(_) => {}
        Type::Tuple(_) => {}
        Type::Verbatim(_) => {}
        _ => (),
    }

    (base_type, type_strings)
}

/// Recursively constructs type path strings with support for generics.
///
/// Walks through a type path (including generic arguments) and builds
/// string representations at each level of nesting.
///
/// # Arguments
///
/// * `counter` - Current nesting level
/// * `type_strings` - Accumulated type strings from parent levels
/// * `type_segments` - The path segments to process
/// * `drop_last_colons` - Whether to remove trailing "::" from type names
///
/// # Returns
///
/// Updated vector of type string tuples
///
/// # Example
///
/// For `std::vec::Vec` with generic `String`:
/// - Processes `std` → `vec` → `Vec`
/// - Then processes generic argument `String`
/// - Returns strings like "Vec with String" at appropriate nesting level
pub(crate) fn construct_type_from_path(
    counter: usize,
    mut type_strings: Vec<(String, String)>,
    type_segments: &syn::punctuated::Punctuated<syn::PathSegment, syn::token::PathSep>,
    mut drop_last_colons: bool,
) -> Vec<(String, String)> {
    let colon2 = "::";
    let comma = ", ";

    let base_type_string = String::new();
    let full_type_string = String::new();
    type_strings.push((base_type_string.clone(), full_type_string.clone()));

    for segment in type_segments.iter() {
        let identity = segment.ident.to_string();
        let identity_str = identity.as_str();

        let (mut base_type_string, mut full_type_string) = type_strings.remove(counter);
        base_type_string.push_str(identity_str);
        base_type_string.push_str(colon2);

        full_type_string.push_str(identity_str);
        full_type_string.push_str(colon2);
        type_strings.insert(counter, (base_type_string, full_type_string));

        match &segment.arguments {
            PathArguments::None => {}
            PathArguments::AngleBracketed(args) => {
                drop_last_colons = false;

                let (mut base_type_string, mut full_type_string) = type_strings.remove(counter);
                if base_type_string.ends_with(":") {
                    base_type_string.pop();
                    base_type_string.pop();
                }

                if full_type_string.ends_with(":") {
                    full_type_string.pop();
                    full_type_string.pop();
                }

                full_type_string.push('<');
                type_strings.insert(
                    counter,
                    (base_type_string.to_string(), full_type_string.to_string()),
                );

                for arg in args.args.iter() {
                    match arg {
                        GenericArgument::Lifetime(_) => {}
                        GenericArgument::Type(sub_ty) => {
                            match &sub_ty {
                                Type::Path(sub_type_path) => {
                                    let full_sub_type_path = &sub_type_path.path;
                                    let sub_type_segments= &full_sub_type_path.segments;

                                    type_strings = construct_type_from_path(counter + 1, type_strings, sub_type_segments, true);
                                },
                                _ => panic!("Types with depth greater than one for angle bracketing not permitted")
                            }

                            let (mut base_sub_type_string, mut full_sub_type_string) =
                                type_strings.remove(counter + 1);
                            base_sub_type_string.push_str(comma);
                            full_sub_type_string.push_str(comma);
                            type_strings
                                .insert(counter + 1, (base_sub_type_string, full_sub_type_string));
                        }
                        _ => {}
                    }
                }

                let (mut base_sub_type_string, mut full_sub_type_string) =
                    type_strings.remove(counter + 1);
                base_sub_type_string.pop();
                base_sub_type_string.pop();

                full_sub_type_string.pop();
                full_sub_type_string.pop();
                type_strings.insert(counter + 1, (base_sub_type_string, full_sub_type_string));

                let (base_sub_type_string, full_sub_type_string) = type_strings.remove(counter + 1);
                let (base_type_string, mut full_type_string) = type_strings.remove(counter);
                full_type_string.push_str(full_sub_type_string.as_str());
                type_strings.insert(counter, (base_type_string, full_type_string));
                type_strings.insert(counter + 1, (base_sub_type_string, full_sub_type_string));

                let (base_type_string, mut full_type_string) = type_strings.remove(counter);
                full_type_string.push('>');
                type_strings.insert(counter, (base_type_string, full_type_string));
            }
            PathArguments::Parenthesized(_) => {}
        };
    }

    if drop_last_colons {
        let (mut base_type_string, mut full_type_string) = type_strings.remove(counter);
        base_type_string.pop();
        base_type_string.pop();

        full_type_string.pop();
        full_type_string.pop();
        type_strings.insert(
            counter,
            (base_type_string.to_string(), full_type_string.to_string()),
        );
    }

    type_strings
}
