use std::prelude::v1::*;

pub(crate) fn param_to_field(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = String::with_capacity(path.len());
    let mut index = 0;

    while index < bytes.len() {
        let byte = bytes[index];
        // Preserve already-braced parameters, including {*rest}.
        if byte == b'{' {
            if let Some(end) = path[index..].find('}') {
                out.push_str(&path[index..=index + end]);
                index += end + 1;
                continue;
            }
        }
        if (byte == b':' || byte == b'*')
            && index + 1 < bytes.len()
            && bytes[index + 1].is_ascii_alphabetic()
        {
            let start = index + 1;
            let mut end = start + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-' || bytes[end] == b'_')
            {
                end += 1;
            }
            out.push('{');
            if byte == b'*' {
                out.push('*');
            }
            out.push_str(&path[start..end]);
            out.push('}');
            index = end;
        } else {
            let character = path[index..]
                .chars()
                .next()
                .expect("index is within the path string");
            out.push(character);
            index += character.len_utf8();
        }
    }

    out
}

pub(crate) fn percent_decode(value: &str) -> Result<String, String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                decoded.push((high << 4) | low);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(decoded).map_err(|error| error.to_string())
}

fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::param_to_field;

    #[test]
    fn converting_parameters_preserves_utf8_path_segments() {
        assert_eq!(param_to_field("/café/:id"), "/café/{id}");
        assert_eq!(param_to_field("/docs/雪/*rest"), "/docs/雪/{*rest}");
        assert_eq!(param_to_field("/docs/{*rest}"), "/docs/{*rest}");
    }
}
