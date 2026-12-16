//! OpenAI-compatible `POST /v1/images/generations`, served by Gemini Enterprise's image tool
//! through the extension (`RUN_IMAGE` out, `IMAGE_DONE` back).

use serde::Deserialize;
use serde_json::{json, Value};

pub const PROMPT_MAX_CHARS: usize = 4000;
/// OpenMausBot gives a custom image provider 120 s; answer before that so it sees our error, not its timeout.
pub const IMAGE_TIMEOUT_SECS: u64 = 115;

#[derive(Debug, Deserialize)]
pub struct ImageRequest {
    pub prompt: Option<String>,
    pub size: Option<String>,
    pub n: Option<u32>,
    pub response_format: Option<String>,
    /// OpenAI-style streaming: `image_generation.completed` as a server-sent event.
    pub stream: Option<bool>,
    /// ge-bridge extension: keep the Gemini chat that made the image (default: it is deleted).
    pub keep_chat: Option<bool>,
}

#[derive(Debug, PartialEq)]
pub struct ValidRequest {
    pub prompt: String,
    pub aspect: Option<&'static str>,
    pub as_url: bool,
    pub stream: bool,
    pub delete_chat: bool,
}

#[derive(Debug, Clone)]
pub struct GeneratedImage {
    pub mime: String,
    pub b64: String,
    /// Whatever Gemini wrote next to the picture.
    pub text: String,
    /// Whether the extension removed the chat from the user's Gemini history.
    pub chat_deleted: bool,
}

impl GeneratedImage {
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.mime, self.b64)
    }

    /// "png", "jpeg" or "webp", as OpenAI's `output_format`.
    pub fn format(&self) -> &str {
        self.mime.strip_prefix("image/").unwrap_or("png")
    }
}

/// "1536x1024" -> 16:9, "1024x1536" -> 9:16, square -> 1:1, "auto"/absent/unparseable -> no hint.
pub fn aspect_for_size(size: Option<&str>) -> Option<&'static str> {
    let (w, h) = size?.trim().split_once(['x', 'X'])?;
    let (w, h): (f64, f64) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = w / h;
    Some(if r > 1.2 { "16:9" } else if r < 1.0 / 1.2 { "9:16" } else { "1:1" })
}

pub fn validate(req: &ImageRequest) -> Result<ValidRequest, String> {
    let prompt = req.prompt.as_deref().map(str::trim).unwrap_or("");
    if prompt.is_empty() {
        return Err("prompt is required".into());
    }
    if prompt.chars().count() > PROMPT_MAX_CHARS {
        return Err(format!("prompt is longer than {PROMPT_MAX_CHARS} characters"));
    }
    if req.n.unwrap_or(1) != 1 {
        return Err("Only n=1 is supported: Gemini Enterprise makes one image per request.".into());
    }
    let as_url = match req.response_format.as_deref() {
        None | Some("b64_json") => false,
        Some("url") => true,
        Some(other) => return Err(format!("response_format '{other}' is not supported; use b64_json or url")),
    };
    Ok(ValidRequest {
        prompt: prompt.to_string(),
        aspect: aspect_for_size(req.size.as_deref()),
        as_url,
        stream: req.stream.unwrap_or(false),
        delete_chat: !req.keep_chat.unwrap_or(false),
    })
}

/// `url` is a data URL: ge-bridge does not host files.
pub fn response_body(img: &GeneratedImage, as_url: bool, created: u64) -> Value {
    let item = if as_url {
        json!({ "url": img.data_url() })
    } else {
        json!({ "b64_json": img.b64 })
    };
    json!({ "created": created, "data": [item] })
}

/// The data of OpenAI's streamed `image_generation.completed` event. Gemini sends no partial images,
/// so a stream has only this event (plus keep-alive comments while Gemini draws).
pub fn completed_event(img: &GeneratedImage, created: u64) -> Value {
    json!({
        "type": "image_generation.completed",
        "b64_json": img.b64,
        "created_at": created,
        "output_format": img.format(),
    })
}

/// `/v1/chat/completions` asks for a picture the OpenRouter way: `"modalities": ["image", "text"]`.
pub fn chat_wants_image(body: &Value) -> bool {
    body.get("modalities")
        .and_then(Value::as_array)
        .is_some_and(|m| m.iter().any(|x| x.as_str() == Some("image")))
}

/// The image prompt and aspect for a chat request that asked for a picture: the last user message's
/// words, and `image_config.aspect_ratio` when given, else an orientation the words name.
pub fn chat_image_request(body: &Value, messages: &[crate::stream::NormalizedMessage]) -> Result<ValidRequest, String> {
    let last = messages.iter().rev().find(|m| m.role == "user").ok_or("The request has no user message to draw.")?;
    if !last.images.is_empty() {
        return Err("Editing an attached image is not supported: Gemini's image tool only takes a text prompt.".into());
    }
    let (words, _) = crate::recovery::user_request_text(&last.text);
    let req = ImageRequest {
        prompt: Some(words.to_string()),
        size: None,
        n: body.get("n").and_then(Value::as_u64).map(|n| n as u32),
        response_format: None,
        stream: body.get("stream").and_then(Value::as_bool),
        keep_chat: body.get("keep_chat").and_then(Value::as_bool),
    };
    let mut valid = validate(&req)?;
    let asked = body.pointer("/image_config/aspect_ratio").and_then(Value::as_str);
    valid.aspect = Some(match asked.and_then(|a| aspect_for_size(Some(&a.replace(':', "x")))) {
        Some(a) => a,
        None => crate::recovery::aspect_for_request(&valid.prompt),
    });
    Ok(valid)
}

/// The assistant message for a chat request that asked for a picture, in OpenRouter's shape:
/// Gemini's text as `content`, the picture as a data URL in `images`.
pub fn chat_image_message(img: &GeneratedImage) -> Value {
    json!({
        "role": "assistant",
        "content": img.text,
        "images": [{ "type": "image_url", "image_url": { "url": img.data_url() } }],
    })
}

/// The extension's `IMAGE_DONE` frame.
pub fn parse_image_done(payload: &Value) -> Result<GeneratedImage, String> {
    if let Some(err) = payload.get("error").and_then(|v| v.as_str()) {
        return Err(err.to_string());
    }
    let b64 = payload.get("b64").and_then(|v| v.as_str()).unwrap_or("");
    if b64.is_empty() {
        return Err("The extension returned no image data.".into());
    }
    let mime = payload.get("mime").and_then(|v| v.as_str()).unwrap_or("image/png");
    if !matches!(mime, "image/png" | "image/jpeg" | "image/webp") {
        return Err(format!("Gemini returned an unsupported image type ({mime})."));
    }
    Ok(GeneratedImage {
        mime: mime.to_string(),
        b64: b64.to_string(),
        text: payload.get("text").and_then(|v| v.as_str()).unwrap_or("").trim().to_string(),
        chat_deleted: payload.get("chatDeleted").and_then(|v| v.as_bool()).unwrap_or(false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(v: Value) -> ImageRequest {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn sizes_map_to_aspects() {
        assert_eq!(aspect_for_size(Some("1024x1024")), Some("1:1"));
        assert_eq!(aspect_for_size(Some("1536x1024")), Some("16:9"));
        assert_eq!(aspect_for_size(Some("1024x1536")), Some("9:16"));
        assert_eq!(aspect_for_size(Some("auto")), None);
        assert_eq!(aspect_for_size(None), None);
        assert_eq!(aspect_for_size(Some("0x10")), None);
    }

    #[test]
    fn validates_openmausbot_request_and_rejects_bad_ones() {
        let ok = validate(&req(json!({ "model": "x", "prompt": " apple ", "response_format": "b64_json", "size": "1024x1024", "n": 1 }))).unwrap();
        assert_eq!(ok, ValidRequest { prompt: "apple".into(), aspect: Some("1:1"), as_url: false, stream: false, delete_chat: true });
        let s = validate(&req(json!({ "prompt": "a", "stream": true, "keep_chat": true }))).unwrap();
        assert!(s.stream && !s.delete_chat);
        assert!(validate(&req(json!({ "prompt": "  " }))).is_err());
        assert!(validate(&req(json!({ "prompt": "a", "n": 2 }))).is_err());
        assert!(validate(&req(json!({ "prompt": "a", "response_format": "png" }))).is_err());
        assert!(validate(&req(json!({ "prompt": "a", "response_format": "url" }))).unwrap().as_url);
    }

    #[test]
    fn chat_requests_for_a_picture() {
        use crate::stream::parse_openai_messages;
        let msgs = |v: Value| parse_openai_messages(v.as_array().unwrap());
        assert!(chat_wants_image(&json!({ "modalities": ["image", "text"] })));
        assert!(!chat_wants_image(&json!({ "modalities": ["text"] })));
        assert!(!chat_wants_image(&json!({})));

        let body = json!({ "modalities": ["image"], "stream": true });
        let m = msgs(json!([{ "role": "user", "content": "a cat" }, { "role": "assistant", "content": "ok" }, { "role": "user", "content": "a red apple, landscape format" }]));
        let r = chat_image_request(&body, &m).unwrap();
        assert_eq!((r.prompt.as_str(), r.aspect, r.stream, r.delete_chat), ("a red apple, landscape format", Some("16:9"), true, true));

        let r = chat_image_request(&json!({ "image_config": { "aspect_ratio": "9:16" }, "keep_chat": true }), &msgs(json!([{ "role": "user", "content": "a tower" }]))).unwrap();
        assert_eq!((r.aspect, r.delete_chat), (Some("9:16"), false));
        assert_eq!(chat_image_request(&json!({}), &msgs(json!([{ "role": "user", "content": "a tower" }]))).unwrap().aspect, Some("1:1"));

        assert!(chat_image_request(&json!({}), &msgs(json!([{ "role": "system", "content": "x" }]))).is_err());
        assert!(chat_image_request(&json!({ "n": 2 }), &msgs(json!([{ "role": "user", "content": "x" }]))).is_err());
        let with_image = msgs(json!([{ "role": "user", "content": [
            { "type": "text", "text": "make it blue" },
            { "type": "image_url", "image_url": { "url": "data:image/png;base64,QUJD" } }
        ] }]));
        assert!(chat_image_request(&json!({}), &with_image).unwrap_err().contains("attached image"));

        let img = GeneratedImage { mime: "image/png".into(), b64: "QUJD".into(), text: "Here".into(), chat_deleted: true };
        assert_eq!(chat_image_message(&img), json!({
            "role": "assistant", "content": "Here",
            "images": [{ "type": "image_url", "image_url": { "url": "data:image/png;base64,QUJD" } }]
        }));
    }

    #[test]
    fn response_and_image_done_shapes() {
        let img = parse_image_done(&json!({ "jobId": "j", "mime": "image/png", "b64": "QUJD" })).unwrap();
        assert_eq!(response_body(&img, false, 7), json!({ "created": 7, "data": [{ "b64_json": "QUJD" }] }));
        assert_eq!(response_body(&img, true, 7)["data"][0]["url"], "data:image/png;base64,QUJD");
        assert_eq!(img.text, "");
        assert!(!img.chat_deleted);
        let with = parse_image_done(&json!({ "mime": "image/jpeg", "b64": "QUJD", "text": " Here it is ", "chatDeleted": true })).unwrap();
        assert_eq!((with.text.as_str(), with.chat_deleted, with.format()), ("Here it is", true, "jpeg"));
        assert_eq!(
            completed_event(&with, 9),
            json!({ "type": "image_generation.completed", "b64_json": "QUJD", "created_at": 9, "output_format": "jpeg" })
        );
        assert_eq!(parse_image_done(&json!({ "error": "no image" })).unwrap_err(), "no image");
        assert!(parse_image_done(&json!({ "b64": "" })).is_err());
        assert!(parse_image_done(&json!({ "b64": "QUJD", "mime": "image/gif" })).is_err());
    }
}
