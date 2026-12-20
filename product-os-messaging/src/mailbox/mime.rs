use std::collections::BTreeMap;

use mailparse::{parse_mail, MailHeaderMap, ParsedMail};
use serde::Serialize;
use uuid::Uuid;

use super::MailboxError;

#[derive(Clone)]
pub struct ParsedMessage {
    pub from_header: Option<String>,
    pub to_headers: Vec<String>,
    pub subject: Option<String>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub text_body: String,
    pub html_body: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub attachments: Vec<ParsedAttachment>,
}

#[derive(Clone)]
pub struct ParsedAttachment {
    pub id: String,
    pub filename: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AttachmentMetadata {
    pub id: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: usize,
}

pub fn parse(raw: &[u8], maximum_attachment_bytes: usize) -> Result<ParsedMessage, MailboxError> {
    let message = parse_mail(raw).map_err(|_| MailboxError::InvalidRequest)?;
    let mut parsed = ParsedMessage {
        from_header: message.headers.get_first_value("From"),
        to_headers: message.headers.get_all_values("To"),
        subject: message.headers.get_first_value("Subject"),
        message_id: message.headers.get_first_value("Message-ID"),
        in_reply_to: message.headers.get_first_value("In-Reply-To"),
        references: message
            .headers
            .get_first_value("References")
            .map(|value| value.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
        text_body: String::new(),
        html_body: None,
        headers: BTreeMap::new(),
        attachments: Vec::new(),
    };
    for header in &message.headers {
        let name = header.get_key().to_ascii_lowercase();
        parsed
            .headers
            .entry(name)
            .and_modify(|value| {
                value.push_str(", ");
                value.push_str(&header.get_value());
            })
            .or_insert_with(|| header.get_value());
    }
    visit_part(&message, &mut parsed, maximum_attachment_bytes)?;
    Ok(parsed)
}

fn visit_part(
    part: &ParsedMail<'_>,
    parsed: &mut ParsedMessage,
    maximum_attachment_bytes: usize,
) -> Result<(), MailboxError> {
    if !part.subparts.is_empty() {
        for child in &part.subparts {
            visit_part(child, parsed, maximum_attachment_bytes)?;
        }
        return Ok(());
    }

    let mime_type = part.ctype.mimetype.to_ascii_lowercase();
    let disposition = part
        .headers
        .get_first_value("Content-Disposition")
        .unwrap_or_default();
    let is_attachment = disposition.to_ascii_lowercase().starts_with("attachment");
    let content_type_header = part
        .headers
        .get_first_value("Content-Type")
        .unwrap_or_default();
    let filename =
        parameter(&disposition, "filename").or_else(|| parameter(&content_type_header, "name"));

    if mime_type == "text/plain" && !is_attachment {
        if parsed.text_body.is_empty() {
            parsed.text_body = part.get_body().map_err(|_| MailboxError::InvalidRequest)?;
        }
    } else if mime_type == "text/html" && !is_attachment {
        if parsed.html_body.is_none() {
            parsed.html_body = Some(part.get_body().map_err(|_| MailboxError::InvalidRequest)?);
        }
    } else {
        let bytes = part
            .get_body_raw()
            .map_err(|_| MailboxError::InvalidRequest)?;
        if bytes.len() > maximum_attachment_bytes {
            return Err(MailboxError::MessageTooLarge);
        }
        parsed.attachments.push(ParsedAttachment {
            id: Uuid::new_v4().to_string(),
            filename: sanitize_filename(filename.unwrap_or_else(|| "attachment".to_owned())),
            content_type: mime_type,
            bytes,
        });
    }
    Ok(())
}

fn parameter(header_value: &str, name: &str) -> Option<String> {
    header_value.split(';').skip(1).find_map(|part| {
        let (key, value) = part.trim().split_once('=')?;
        if key.trim().eq_ignore_ascii_case(name) {
            Some(value.trim().trim_matches('"').to_owned())
        } else {
            None
        }
    })
}

pub fn sanitize_filename(value: String) -> String {
    let sanitized = value
        .chars()
        .filter(|character| !character.is_control() && !matches!(character, '/' | '\\' | '"' | ';'))
        .take(180)
        .collect::<String>();
    if sanitized.trim().is_empty() {
        "attachment".to_owned()
    } else {
        sanitized
    }
}
