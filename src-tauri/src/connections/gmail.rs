use super::downloads::{bounded_bytes, DownloadTarget};
use super::*;

mod text;

const MAX_ATTACHMENT_BYTES: usize = 50 * 1024 * 1024;
// Full messages can contain embedded attachment data. Bound the encoded response too.
const MAX_MESSAGE_BYTES: usize = MAX_ATTACHMENT_BYTES * 4 / 3 + 1024 * 1024;

#[derive(Clone, Copy)]
enum PartUse {
    MessageText,
    Attachment,
}

impl ConnectionRuntime {
    async fn gmail_json(&self, input: &Value, path: &str) -> Result<Value, String> {
        let response = self
            .google_request(
                input,
                Method::GET,
                &format!("https://gmail.googleapis.com/gmail/v1/users/me/{path}"),
                &[("format", "full".into())],
                None,
            )
            .await?;
        serde_json::from_slice(&bounded_bytes(response, MAX_MESSAGE_BYTES).await?)
            .map_err(|error| format!("Gmail returned invalid JSON: {error}"))
    }

    pub(super) async fn gmail_read(&self, input: &Value) -> Result<Value, String> {
        if let Some(id) = string(input, "message_id") {
            let message = self
                .gmail_json(input, &format!("messages/{}", url_encode(&id)))
                .await?;
            return Ok(json!({"message": self.gmail_message(input, &message).await?}));
        }
        let id = required_string(input, "thread_id")?;
        let thread = self
            .gmail_json(input, &format!("threads/{}", url_encode(&id)))
            .await?;
        let mut messages = Vec::new();
        for message in thread
            .get("messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            messages.push(self.gmail_message(input, message).await?);
        }
        Ok(json!({"threadId": id, "messages": messages}))
    }

    async fn gmail_message(&self, input: &Value, message: &Value) -> Result<Value, String> {
        let headers = gmail_headers(message.get("payload"));
        let mut attachments = Vec::new();
        let mut body_parts = Vec::new();
        if let Some(payload) = message.get("payload") {
            collect_parts(payload, &mut attachments, &mut body_parts);
        }
        let mut text_sections = Vec::new();
        for part in body_parts {
            let id = required_json_string(message, "id")?;
            let bytes = self
                .gmail_part_bytes(input, &id, part, PartUse::MessageText)
                .await?;
            let text = text::body_text(part, &bytes);
            if !text.is_empty() {
                text_sections.push(text);
            }
        }
        let body = text_sections.join("\n");
        Ok(json!({
            "id": message.get("id"), "threadId": message.get("threadId"),
            "labelIds": message.get("labelIds"),
            "snippet": message.get("snippet"), "internalDate": message.get("internalDate"),
            "from": headers.get("from"), "to": headers.get("to"), "cc": headers.get("cc"),
            "replyTo": headers.get("reply-to"),
            "subject": headers.get("subject"), "date": headers.get("date"),
            "messageId": headers.get("message-id"), "body": body,
            "attachments": attachments.into_iter().map(attachment_metadata).collect::<Vec<_>>()
        }))
    }

    pub(super) async fn gmail_download(&self, input: &Value) -> Result<Value, String> {
        let id = required_string(input, "message_id")?;
        // Gmail assigns an empty partId to a root attachment.
        let part_id = input
            .get("part_id")
            .and_then(Value::as_str)
            .ok_or("part_id is required.")?;
        let message = self
            .gmail_json(input, &format!("messages/{}", url_encode(&id)))
            .await?;
        let mut parts = Vec::new();
        if let Some(payload) = message.get("payload") {
            collect_parts(payload, &mut parts, &mut Vec::new());
        }
        let part = parts
            .into_iter()
            .find(|part| part["partId"].as_str() == Some(part_id))
            .ok_or("That attachment part is not in this message. Read the message again.")?;
        let metadata = attachment_metadata(part);
        let size = part_size(part)?;
        let account = required_string(input, "account")?;
        let target = DownloadTarget::new(
            "gmail",
            &account,
            &json!([id, part_id, metadata]),
            metadata["filename"].as_str().unwrap_or("attachment"),
            metadata["mimeType"]
                .as_str()
                .unwrap_or("application/octet-stream"),
        )?;
        let file = if let Some(file) = target.cached(Some(size), None)? {
            file
        } else {
            let bytes = self
                .gmail_part_bytes(input, &id, part, PartUse::Attachment)
                .await?;
            target.save(&bytes)?
        };
        Ok(json!({"messageId": id, "partId": part_id, "attachment": file}))
    }

    async fn gmail_part_bytes(
        &self,
        input: &Value,
        id: &str,
        part: &Value,
        usage: PartUse,
    ) -> Result<Vec<u8>, String> {
        let context = |error| {
            let kind = match usage {
                PartUse::MessageText => "text",
                PartUse::Attachment => "attachment",
            };
            let part_id = part["partId"].as_str().unwrap_or("unknown");
            format!("Gmail message {id}, {kind} part {part_id:?}: {error}")
        };
        let expected_size = part_size(part).map_err(&context)?;
        let external;
        let body = if let Some(attachment_id) =
            part.pointer("/body/attachmentId").and_then(Value::as_str)
        {
            let response = self
                .google_request(
                    input,
                    Method::GET,
                    &format!(
                        "https://gmail.googleapis.com/gmail/v1/users/me/messages/{}/attachments/{}",
                        url_encode(id),
                        url_encode(attachment_id)
                    ),
                    &[],
                    None,
                )
                .await?;
            external =
                serde_json::from_slice::<Value>(&bounded_bytes(response, MAX_MESSAGE_BYTES).await?)
                    .map_err(|error| format!("Gmail returned invalid attachment JSON: {error}"))?;
            &external
        } else {
            part.get("body").ok_or("Gmail part body is missing.")?
        };
        decode_part(body, expected_size, usage).map_err(context)
    }
}

fn part_size(part: &Value) -> Result<u64, String> {
    let size = part
        .pointer("/body/size")
        .and_then(Value::as_u64)
        .ok_or("Gmail part size is missing.")?;
    if size > MAX_ATTACHMENT_BYTES as u64 {
        return Err("Gmail part exceeds the 50 MiB limit.".into());
    }
    Ok(size)
}

fn decode_part(body: &Value, expected_size: u64, usage: PartUse) -> Result<Vec<u8>, String> {
    let data = body
        .get("data")
        .and_then(Value::as_str)
        .ok_or("Gmail part data is missing.")?;
    if data.len() > MAX_MESSAGE_BYTES || expected_size > MAX_ATTACHMENT_BYTES as u64 {
        return Err("Gmail part exceeds the 50 MiB limit.".into());
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(data.trim_end_matches('='))
        .map_err(|_| "Gmail part has invalid base64url data.".to_string())?;
    if bytes.len() > MAX_ATTACHMENT_BYTES {
        return Err("Gmail part exceeds the 50 MiB limit.".into());
    }
    // Gmail can convert text to UTF-8 while retaining the original MIME size.
    // Downloads must still match their metadata before entering the file cache.
    if matches!(usage, PartUse::Attachment)
        && (bytes.len() as u64 != expected_size
            || body.get("size").and_then(Value::as_u64) != Some(expected_size))
    {
        return Err(format!(
            "Gmail attachment size does not match its metadata: expected {expected_size} bytes, received {} bytes, response size {}.",
            bytes.len(), body.get("size").unwrap_or(&Value::Null)
        ));
    }
    Ok(bytes)
}

fn collect_parts<'a>(
    part: &'a Value,
    attachments: &mut Vec<&'a Value>,
    bodies: &mut Vec<&'a Value>,
) {
    let mime = part["mimeType"].as_str().unwrap_or("").to_ascii_lowercase();
    let headers = gmail_headers(Some(part));
    let disposition = headers
        .get("content-disposition")
        .map(|value| value.split(';').next().unwrap_or("").trim());
    let named = part["filename"]
        .as_str()
        .is_some_and(|name| !name.is_empty());
    let text = matches!(mime.as_str(), "text/plain" | "text/html");
    if named
        || disposition.is_some_and(|value| value.eq_ignore_ascii_case("attachment"))
        || (!text && !mime.starts_with("multipart/"))
    {
        attachments.push(part);
    } else if let Some(parts) = part["parts"].as_array() {
        if mime == "multipart/alternative" {
            // Alternatives describe the same content. Choose one branch, with
            // plain text preferred. Mixed parts are separate content and stay ordered.
            let mut selected = Vec::new();
            for child in parts {
                let mut candidate = Vec::new();
                collect_parts(child, attachments, &mut candidate);
                if body_preference(&candidate) >= body_preference(&selected) {
                    selected = candidate;
                }
            }
            bodies.extend(selected);
        } else {
            for child in parts {
                collect_parts(child, attachments, bodies);
            }
        }
    } else if text {
        bodies.push(part);
    }
}

fn body_preference(parts: &[&Value]) -> u8 {
    if parts.iter().any(|part| {
        part["mimeType"]
            .as_str()
            .is_some_and(|mime| mime.eq_ignore_ascii_case("text/plain"))
    }) {
        2
    } else {
        u8::from(!parts.is_empty())
    }
}

fn attachment_metadata(part: &Value) -> Value {
    let headers = gmail_headers(Some(part));
    let disposition = headers
        .get("content-disposition")
        .map(|value| value.split(';').next().unwrap_or("").trim());
    let inline = disposition.is_some_and(|value| value.eq_ignore_ascii_case("inline"))
        || (headers.contains_key("content-id")
            && !disposition.is_some_and(|value| value.eq_ignore_ascii_case("attachment")));
    let mut result = json!({
        "partId": part.get("partId"), "filename": part.get("filename"),
        "mimeType": part.get("mimeType"), "size": part.pointer("/body/size"),
        "inline": inline
    });
    if let Some(id) = part.pointer("/body/attachmentId") {
        result["attachmentId"] = id.clone();
    }
    if let Some(id) = headers.get("content-id") {
        result["contentId"] = json!(id);
    }
    result
}

#[cfg(test)]
mod tests;
