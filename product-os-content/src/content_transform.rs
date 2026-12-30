//! Content transformation module
//!
//! Handles template variable substitution, expression evaluation, and markup transformation
//! for content rendering. Supports various content formats, interactive markup elements,
//! and dynamic content generation.

// Allow clippy lints for this private module - these are stylistic and don't affect the public API
#![allow(clippy::collapsible_match)]
#![allow(clippy::unnecessary_to_owned)]
#![allow(clippy::explicit_counter_loop)]

use crate::ProductOSContentFormat;
use evalexpr::{ContextWithMutableVariables, HashMapContext};
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::{hash_set::HashSet, HashMap};
use std::sync::OnceLock;

fn content_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"([#][{]([a-zA-Z0-9_-]+)[}])").unwrap())
}

fn content_variables_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"([@][{]([a-zA-Z0-9_-]+)[}])").unwrap())
}

fn form_variables_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"([@][@][{]([a-zA-Z0-9_-]+)[}])").unwrap())
}

fn stored_variables_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"([@][!][{]([a-zA-Z0-9_-]+)[}])").unwrap())
}

fn interact_markup_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"([@][\[]([a-zA-Z0-9_-]+)[\]])").unwrap())
}

fn interact_markup_icon_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(^=(fa[srlb][ ][-a-z ]+))").unwrap())
}

fn interact_markup_image_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(^=image[ ]([-a-zA-Z0-9:;\/?&%.,_#+=]+)([ ]([0-9]+)([ ]([0-9]+))?)?)").unwrap()
    })
}

fn interact_markup_file_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(^=file[ ]([-a-zA-Z0-9:;\/?&%.,_#+=]+)([ ]([-_a-zA-Z0-9.]+))?)").unwrap()
    })
}

fn interact_markup_video_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(^=video[ ]([-a-zA-Z0-9:;\/?&%.,_#+=]+)([ ]([0-9]+)([ ]([0-9]+))?)?)").unwrap()
    })
}

fn interact_markup_audio_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(^=audio[ ]([-a-zA-Z0-9:;\/?&%.,_#+=]+)?)").unwrap())
}

fn interact_markup_link_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(^=link[ ]([-a-zA-Z0-9:\/?&%._#+]+)([ ]([-_a-zA-Z0-9]+))?)").unwrap()
    })
}

fn interact_markup_newline_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(^=(newline))").unwrap())
}

/// Configuration options for content transformation
#[derive(Debug)]
pub struct ProductOSContentOptions {
    options: Value,
}

impl ProductOSContentOptions {
    /// Creates new content options from a JSON value
    pub fn new(map: Value) -> Self {
        Self { options: map }
    }
}

impl Default for ProductOSContentOptions {
    fn default() -> Self {
        Self {
            options: Value::Object(Map::new()),
        }
    }
}

/// Error during property access
#[derive(Debug)]
enum PropertyError {
    NoMatchingProperty,
    NotAnObject,
    InvalidProperty,
}

/// Error during content transformation
pub enum TransformError {
    /// Value type is invalid for the operation
    ValueInvalid,
    /// Content format is invalid
    FormatInvalid,
    /// Expression evaluation failed
    ExpressionError,
}

/// Transforms content by applying variable substitutions, evaluations, and markup processing
///
/// This is the main content transformation function. It:
/// 1. Replaces content elements (#{element})
/// 2. Substitutes variables (@{var}, @@{form_var}, @!{stored_var})
/// 3. Evaluates expressions (@!{expression})
/// 4. Processes interactive markup (@[icon], =image, =video, etc.)
/// 5. Converts Markdown to HTML if applicable
/// 6. Purifies HTML content
///
/// # Arguments
///
/// * `content` - The content string to transform
/// * `data` - Optional JSON data object for variable lookups
/// * `variables` - Optional variable map for substitutions
/// * `options_provided` - Optional configuration for transformation
///
/// # Returns
///
/// * `Ok(String)` - The transformed content
/// * `Err(TransformError)` - Transformation failed
///
/// # Examples
///
/// ```rust,ignore
/// // This is an internal function not exposed in the public API
/// use serde_json::json;
///
/// let result = transform_content(
///     "Hello #{name}!".to_string(),
///     Some(json!({"name": "World"})),
///     None,
///     None
/// );
/// ```
pub fn transform_content(
    content: String,
    data: Option<Value>,
    variables: Option<Map<String, Value>>,
    options_provided: Option<ProductOSContentOptions>,
) -> Result<String, TransformError> {
    let mut result_content = content;

    let data = data.unwrap_or_default();

    let variables = match variables {
        None => Map::new(),
        Some(var) => var,
    };

    let options = match options_provided {
        None => ProductOSContentOptions::default()
            .options
            .as_object()
            .unwrap()
            .to_owned(),
        Some(opts) => opts.options.as_object().unwrap().to_owned(),
    };

    let content = match data.get("content") {
        Some(v) => v.to_owned(),
        None => Value::Object(Map::new()),
    };

    let content_format = match data.get("contentFormat") {
        Some(v) => match v.to_owned().as_str() {
            None => return Err(TransformError::FormatInvalid),
            Some(s) => match ProductOSContentFormat::try_from_str(s) {
                Some(fmt) => fmt,
                None => return Err(TransformError::FormatInvalid),
            },
        },
        None => ProductOSContentFormat::Text,
    };

    let form = match data.get("form") {
        Some(v) => v.to_owned(),
        None => Value::Object(Map::new()),
    };

    let values = match data.get("values") {
        Some(v) => v.to_owned(),
        None => Value::Object(Map::new()),
    };

    // Perform any label / content replacements relevant to fields
    match options.get("contentReplacements") {
        None => {}
        Some(replace) => {
            if replace.as_bool().unwrap() {
                for matches in content_regex().captures_iter(result_content.to_owned().as_str()) {
                    match find_prop(content.clone(), matches[2].to_string()) {
                        Ok(value) => {
                            match content_format {
                                ProductOSContentFormat::Text => match value {
                                    serde_json::Value::String(value) => {
                                        result_content =
                                            result_content.replace(&matches[1], value.as_str())
                                    }
                                    _ => return Err(TransformError::ValueInvalid),
                                },
                                ProductOSContentFormat::Block => {
                                    // TODO: Implement block
                                    return Err(TransformError::FormatInvalid);
                                }
                                ProductOSContentFormat::Binary => {
                                    return Err(TransformError::FormatInvalid)
                                }
                            }

                            /*
                            match value {
                                serde_json::Value::Bool(value) => result_content = result_content.replace(&matches[1], value.to_string().as_str()),
                                serde_json::Value::Number(value) => result_content = result_content.replace(&matches[1], value.to_string().as_str()),
                                serde_json::Value::String(value) => result_content = result_content.replace(&matches[1], value.as_str()),
                                _ => {}
                            }
                            */
                        }
                        Err(_e) => {}
                    }
                }
            }
        }
    }

    // Perform form data variable replacements
    match options.get("formReplacements") {
        None => {}
        Some(replace) => {
            if replace.as_bool().unwrap() {
                for matches in
                    form_variables_regex().captures_iter(result_content.to_owned().as_str())
                {
                    match find_prop(form.clone(), matches[2].to_string()) {
                        Ok(value) => match value {
                            serde_json::Value::Bool(value) => {
                                result_content =
                                    result_content.replace(&matches[1], value.to_string().as_str())
                            }
                            serde_json::Value::Number(value) => {
                                result_content =
                                    result_content.replace(&matches[1], value.to_string().as_str())
                            }
                            serde_json::Value::String(value) => {
                                result_content = result_content.replace(&matches[1], value.as_str())
                            }
                            _ => {}
                        },
                        Err(_) => return Err(TransformError::ValueInvalid),
                    }
                }
            }
        }
    }

    // Perform stored value variable replacements
    match options.get("valueReplacements") {
        None => {}
        Some(replace) => {
            if replace.as_bool().unwrap() {
                for matches in
                    stored_variables_regex().captures_iter(result_content.to_owned().as_str())
                {
                    match find_prop(values.clone(), matches[2].to_string()) {
                        Ok(value) => match value {
                            serde_json::Value::Bool(value) => {
                                result_content =
                                    result_content.replace(&matches[1], value.to_string().as_str())
                            }
                            serde_json::Value::Number(value) => {
                                result_content =
                                    result_content.replace(&matches[1], value.to_string().as_str())
                            }
                            serde_json::Value::String(value) => {
                                result_content = result_content.replace(&matches[1], value.as_str())
                            }
                            _ => {}
                        },
                        Err(_) => return Err(TransformError::ValueInvalid),
                    }
                }
            }
        }
    }

    // Special URL matching
    //    if (content.startsWith('http://localhost:3030/media/image/'))
    //    else if (content.startsWith('http://localhost:3030/media/file/'))
    //    else if (content.startsWith('http://localhost:3030/media/video/'))
    //    else if (content.startsWith('http://localhost:3030/media/audio/'))
    match options.get("urlReplacements") {
        None => {}
        Some(replace) => {
            if replace.as_bool().unwrap() {
                let url_list = options
                    .get("urlReplacementList")
                    .unwrap()
                    .as_array()
                    .unwrap();

                for url in url_list {
                    let escaped = regex::escape(url.as_str().unwrap_or_default());
                    for matches in Regex::new(&escaped)
                        .unwrap()
                        .captures_iter(result_content.to_owned().as_str())
                    {
                        match find_prop(content.clone(), matches[2].to_string()) {
                            Ok(value) => match value {
                                serde_json::Value::Bool(value) => {
                                    result_content = result_content
                                        .replace(&matches[1], value.to_string().as_str())
                                }
                                serde_json::Value::Number(value) => {
                                    result_content = result_content
                                        .replace(&matches[1], value.to_string().as_str())
                                }
                                serde_json::Value::String(value) => {
                                    result_content =
                                        result_content.replace(&matches[1], value.as_str())
                                }
                                _ => {}
                            },
                            Err(_) => return Err(TransformError::ValueInvalid),
                        }
                    }
                }
            }
        }
    }

    // Perform any label / content replacements relevant to fields
    match options.get("variableReplacements") {
        None => {}
        Some(replace) => {
            if replace.as_bool().unwrap() {
                for matches in
                    content_variables_regex().captures_iter(result_content.to_owned().as_str())
                {
                    let value = evaluate(matches[2].to_string(), &variables);

                    match value {
                        Ok(val) => {
                            result_content =
                                result_content.replace(&matches[1], val.to_string().as_str())
                        }
                        Err(_) => return Err(TransformError::ExpressionError),
                    }
                }
            }
        }
    }

    let content_type = options.get("contentType").map(|c| c.as_str().unwrap());

    let images = match variables.get("images") {
        Some(v) => match v {
            Value::Object(map) => map.to_owned(),
            _ => Map::new(),
        },
        None => Map::new(),
    };

    let files = match variables.get("files") {
        Some(v) => match v {
            Value::Object(map) => map.to_owned(),
            _ => Map::new(),
        },
        None => Map::new(),
    };

    let videos = match variables.get("videos") {
        Some(v) => match v {
            Value::Object(map) => map.to_owned(),
            _ => Map::new(),
        },
        None => Map::new(),
    };

    let audios = match variables.get("audios") {
        Some(v) => match v {
            Value::Object(map) => map.to_owned(),
            _ => Map::new(),
        },
        None => Map::new(),
    };

    match options.get("markupReplacements") {
        None => {}
        Some(replace) => {
            if replace.as_bool().unwrap() {
                for matches in
                    interact_markup_regex().captures_iter(result_content.to_owned().as_str())
                {
                    // Icon - Font Awesome Matching
                    match options.get("iconReplacements") {
                        None => {}
                        Some(replace) => {
                            if replace.as_bool().unwrap() {
                                for markup_matches in
                                    interact_markup_icon_regex().captures_iter(&matches[2])
                                {
                                    let value = markup_matches[2].to_string();
                                    result_content = result_content.replace(
                                        &matches[1],
                                        format!("<i class=\"{value}\"></i>").as_str(),
                                    );
                                }
                            }
                        }
                    }

                    // Image matching
                    match options.get("imageReplacements") {
                        None => {}
                        Some(replace) => {
                            if replace.as_bool().unwrap() {
                                for markup_matches in
                                    interact_markup_image_regex().captures_iter(&matches[2])
                                {
                                    let image = images
                                        .get(&markup_matches[2])
                                        .map(|img| img.as_object().unwrap().to_owned());

                                    match content_type {
                                        Some("image") | Some("gif") | Some("sticker") => {
                                            match image {
                                                None => {
                                                    if markup_matches[2].contains("base64,")
                                                        || markup_matches[2].contains("https://")
                                                    {
                                                        result_content =
                                                            markup_matches[2].to_string();
                                                    }
                                                }
                                                Some(img) => {
                                                    let data =
                                                        img.get("data").unwrap().as_str().unwrap();
                                                    result_content = data.to_string();
                                                }
                                            }
                                        }
                                        _ => match image {
                                            None => {
                                                if markup_matches[2].contains("base64,")
                                                    || markup_matches[2].contains("https://")
                                                {
                                                    result_content = result_content
                                                        .replace(&matches[1], &markup_matches[2]);
                                                }
                                            }
                                            Some(img) => {
                                                let data =
                                                    img.get("data").unwrap().as_str().unwrap();
                                                result_content =
                                                    result_content.replace(&matches[1], data);
                                            }
                                        },
                                    }
                                }
                            }
                        }
                    }

                    // File matching
                    match options.get("fileReplacements") {
                        None => {}
                        Some(replace) => {
                            if replace.as_bool().unwrap() {
                                for markup_matches in
                                    interact_markup_file_regex().captures_iter(&matches[2])
                                {
                                    let file = files
                                        .get(&markup_matches[2])
                                        .map(|fil| fil.as_object().unwrap().to_owned());

                                    match content_type {
                                        Some("file") => match file {
                                            None => {
                                                if markup_matches[2].contains("base64,")
                                                    || markup_matches[2].contains("https://")
                                                {
                                                    result_content = markup_matches[2].to_string();
                                                }
                                            }
                                            Some(fil) => {
                                                let data =
                                                    fil.get("data").unwrap().as_str().unwrap();
                                                result_content = data.to_string();
                                            }
                                        },
                                        _ => match file {
                                            None => {
                                                if markup_matches[2].contains("base64,")
                                                    || markup_matches[2].contains("https://")
                                                {
                                                    result_content = result_content
                                                        .replace(&matches[1], &markup_matches[2]);
                                                }
                                            }
                                            Some(fil) => {
                                                let data =
                                                    fil.get("data").unwrap().as_str().unwrap();
                                                result_content =
                                                    result_content.replace(&matches[1], data);
                                            }
                                        },
                                    }
                                }
                            }
                        }
                    }

                    // Video matching
                    match options.get("videoReplacements") {
                        None => {}
                        Some(replace) => {
                            if replace.as_bool().unwrap() {
                                for markup_matches in
                                    interact_markup_video_regex().captures_iter(&matches[2])
                                {
                                    let video = videos
                                        .get(&markup_matches[2])
                                        .map(|vid| vid.as_object().unwrap().to_owned());

                                    match content_type {
                                        Some("video") | Some("gif") | Some("sticker") => {
                                            match video {
                                                None => {
                                                    if markup_matches[2].contains("base64,")
                                                        || markup_matches[2].contains("https://")
                                                    {
                                                        result_content =
                                                            markup_matches[2].to_string();
                                                    }
                                                }
                                                Some(vid) => {
                                                    let data =
                                                        vid.get("data").unwrap().as_str().unwrap();
                                                    result_content = data.to_string();
                                                }
                                            }
                                        }
                                        _ => match video {
                                            None => {
                                                if markup_matches[2].contains("base64,")
                                                    || markup_matches[2].contains("https://")
                                                {
                                                    result_content = result_content
                                                        .replace(&matches[1], &markup_matches[2]);
                                                }
                                            }
                                            Some(vid) => {
                                                let data =
                                                    vid.get("data").unwrap().as_str().unwrap();
                                                result_content =
                                                    result_content.replace(&matches[1], data);
                                            }
                                        },
                                    }
                                }
                            }
                        }
                    }

                    // Audio matching
                    match options.get("audioReplacements") {
                        None => {}
                        Some(replace) => {
                            if replace.as_bool().unwrap() {
                                for markup_matches in
                                    interact_markup_audio_regex().captures_iter(&matches[2])
                                {
                                    let audio = audios
                                        .get(&markup_matches[2])
                                        .map(|aud| aud.as_object().unwrap().to_owned());

                                    match content_type {
                                        Some("audio") => match audio {
                                            None => {
                                                if markup_matches[2].contains("base64,")
                                                    || markup_matches[2].contains("https://")
                                                {
                                                    result_content = markup_matches[2].to_string();
                                                }
                                            }
                                            Some(aud) => {
                                                let data =
                                                    aud.get("data").unwrap().as_str().unwrap();
                                                result_content = data.to_string();
                                            }
                                        },
                                        _ => match audio {
                                            None => {
                                                if markup_matches[2].contains("base64,")
                                                    || markup_matches[2].contains("https://")
                                                {
                                                    result_content = result_content
                                                        .replace(&matches[1], &markup_matches[2]);
                                                }
                                            }
                                            Some(aud) => {
                                                let data =
                                                    aud.get("data").unwrap().as_str().unwrap();
                                                result_content =
                                                    result_content.replace(&matches[1], data);
                                            }
                                        },
                                    }
                                }
                            }
                        }
                    }

                    // Link matching
                    match options.get("linkReplacements") {
                        None => {}
                        Some(replace) => {
                            if replace.as_bool().unwrap() {
                                for markup_matches in
                                    interact_markup_link_regex().captures_iter(&matches[2])
                                {
                                    let value = if !markup_matches[4].is_empty() {
                                        let mut text = markup_matches[4].to_string();
                                        let link = markup_matches[2].to_string();
                                        text.push_str(format!(" [{link}]").as_str());
                                        text
                                    } else {
                                        markup_matches[2].to_string()
                                    };

                                    result_content =
                                        result_content.replace(&matches[1], value.as_str());
                                }
                            }
                        }
                    }

                    // New line matching
                    match options.get("newLineReplacements") {
                        None => {}
                        Some(replace) => {
                            if replace.as_bool().unwrap() {
                                for _ in interact_markup_newline_regex().captures_iter(&matches[2])
                                {
                                    let value = "\n";
                                    result_content = result_content.replace(&matches[1], value);
                                }
                            }
                        }
                    }
                }

                match options.get("paragraphMarkdown") {
                    None => {}
                    Some(replace) => {
                        if replace.as_bool().unwrap() {
                            result_content = generate_markdown(result_content, None);
                        } else {
                            // render inline
                            result_content = generate_markdown(result_content, None);
                        }
                    }
                }
            }
        }
    }

    match options.get("htmlToText") {
        None => {}
        Some(replace) => {
            if replace.as_bool().unwrap() {
                result_content = html_to_text(result_content);
            }
        }
    }

    match options.get("skipTrim") {
        None => result_content = result_content.trim().to_string(),
        Some(replace) => {
            if !replace.as_bool().unwrap() {
                result_content = result_content.trim().to_string();
            }
        }
    }

    let html_purify_options = options.get("htmlPurifyConfig").map(|map| map.to_owned());

    match options.get("htmlPurify") {
        None => {}
        Some(replace) => {
            if replace.as_bool().unwrap() {
                result_content = html_purify(result_content, html_purify_options)
            }
        }
    }

    Ok(result_content)
}

enum EvaluateError {
    Error,
}

fn find_prop(value: Value, property: String) -> Result<Value, PropertyError> {
    let prop: Vec<&str> = property.splitn(2, ".").collect();

    match prop.len() {
        1 => match value {
            Value::Object(obj) => match obj.get(prop[0]) {
                None => Err(PropertyError::NoMatchingProperty),
                Some(v) => Ok(v.to_owned()),
            },
            _ => Err(PropertyError::NotAnObject),
        },
        2 => {
            let remaining_properties = prop[1];

            match value {
                Value::Object(obj) => match obj.get(prop[0]) {
                    None => Err(PropertyError::NoMatchingProperty),
                    Some(v) => find_prop(v.to_owned(), remaining_properties.to_string()),
                },
                _ => Err(PropertyError::NotAnObject),
            }
        }
        _ => Err(PropertyError::InvalidProperty),
    }
}

fn build_evaluate_context(variables: &Map<String, Value>) -> evalexpr::HashMapContext {
    let mut context = HashMapContext::new();

    for (name, value) in internal_build_evaluate_context(variables).iter() {
        if context.set_value(name.to_owned(), value.to_owned()).is_ok() {}
    }

    context
}

fn internal_build_evaluate_context(
    variables: &Map<String, Value>,
) -> HashMap<String, evalexpr::Value> {
    let mut context = HashMap::new();

    for (name, value) in variables.to_owned() {
        match value {
            Value::Bool(b) => {
                context.insert(name, evalexpr::Value::Boolean(b));
            }
            Value::Number(n) => {
                context.insert(name, evalexpr::Value::Int(n.as_i64().unwrap()));
            }
            Value::String(s) => {
                context.insert(name, evalexpr::Value::String(s));
            }
            Value::Array(a) => {
                let mut array_map = Map::new();

                let mut counter = 0;
                for element in a {
                    let mut element_name = name.to_owned();
                    element_name.push('.');
                    element_name.push_str(counter.to_string().as_str());
                    array_map.insert(element_name, element);
                    counter += 1;
                }

                let result = internal_build_evaluate_context(&array_map);

                for (name, value) in result.iter() {
                    context.insert(name.to_owned(), value.to_owned());
                }
            }
            Value::Object(o) => {
                let mut object_map = Map::new();

                for (el_name, el_value) in o {
                    let mut element_name = name.to_owned();
                    element_name.push('.');
                    element_name.push_str(el_name.as_str());
                    object_map.insert(element_name, el_value);
                }

                let result = internal_build_evaluate_context(&object_map);

                for (name, value) in result.iter() {
                    context.insert(name.to_owned(), value.to_owned());
                }
            }
            Value::Null => {
                context.insert(name, evalexpr::Value::Empty);
            }
        }
    }

    context
}

fn evaluate(
    expression: String,
    variables: &Map<String, Value>,
) -> Result<evalexpr::Value, EvaluateError> {
    let context = build_evaluate_context(variables);

    match evalexpr::eval_with_context(expression.as_str(), &context) {
        Ok(res) => Ok(res),
        Err(_) => Err(EvaluateError::Error),
    }
}

fn generate_markdown(content: String, options: Option<pulldown_cmark::Options>) -> String {
    let options = match options {
        None => pulldown_cmark::Options::empty(),
        Some(opt) => opt,
    };

    let md_parsed = pulldown_cmark::Parser::new_ext(content.as_str(), options);
    let mut html = String::new();

    pulldown_cmark::html::push_html(&mut html, md_parsed);

    html
}

fn html_to_text(content: String) -> String {
    html_escape::decode_html_entities(html2text::from_read(content.as_bytes(), usize::MAX).as_str())
        .to_string()
}

fn html_purify(content: String, options: Option<Value>) -> String {
    let mut tags = vec![
        String::from("!DOCTYPE"),
        String::from("html"),
        String::from("head"),
        String::from("title"),
        String::from("body"),
    ];

    match options {
        None => {}
        Some(opts) => {
            if let Value::Object(o) = opts {
                match o.get("tags") {
                    None => {}
                    Some(t) => {
                        if let Value::Array(ta) = t {
                            tags = vec![];

                            for t in ta {
                                if let Value::String(s) = t {
                                    tags.push(s.to_owned())
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let sanitized = ammonia::Builder::default()
        .add_tags(tags.as_slice())
        .add_generic_attributes(HashSet::from(["target"]))
        .url_schemes(HashSet::from([
            "https", "mailto", "tel", "callto", "cid", "xmpp", "data",
        ]))
        .clean(content.as_str())
        .to_string();
    sanitized
}

#[cfg(test)]
mod sanitizer_tests {
    use super::html_purify;

    #[test]
    fn sanitizer_keeps_safe_markup_and_removes_active_content() {
        let output = html_purify(
            "<p>Hello <strong>world</strong><script>alert(1)</script><a href=\"javascript:alert(1)\">link</a></p>".into(),
            None,
        );
        assert!(output.contains("<strong>world</strong>"));
        assert!(!output.contains("<script"));
        assert!(!output.contains("javascript:"));
    }
}
