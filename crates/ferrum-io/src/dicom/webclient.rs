//! Blocking DICOMweb client on `ureq` (rustls-with-**ring**), replacing the
//! `dicom-web`/reqwest client whose rustls used **aws-lc-rs** — a native C
//! build (`aws-lc-sys`) that fails on the dev Windows machine under antivirus
//! (`D8050`, L57). ring ships prebuilt assembly, so no C compiler runs and the
//! Windows build is clean. Only the three services FERRUM uses are implemented:
//! QIDO-RS series query, WADO-RS series retrieval and STOW-RS store
//! ([design](../../../../docs/dicomweb.md), ADR 0021).
//!
//! The client is synchronous (ureq is blocking); the repository and the STOW
//! sender call it directly, with no async runtime. Errors carry a category
//! only — never a URL, query value or credential — and are mapped to
//! [`RepositoryError`] by [`super::web::map_web_error`].

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine;
use dicom_core::Tag;
use dicom_json::DicomJson;
use dicom_object::mem::InMemDicomObject;
use dicom_object::FileDicomObject;

/// A categorized DICOMweb failure. Messages are built by the mapper naming the
/// host only; this type never carries a URL, query value or credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebError {
    /// The connection could not be established (refused, host not found).
    Connect,
    /// The configured deadline expired.
    Timeout,
    /// The response body could not be read.
    Body,
    /// Any other request failure.
    Request,
    /// A non-success HTTP status.
    HttpStatus(u16),
    /// The response is not DICOM JSON (content type or deserialization).
    NotJson,
    /// The response is not DICOM (multipart or Part 10 parsing).
    NotDicom,
}

/// A blocking DICOMweb client for one service root.
#[derive(Debug, Clone)]
pub(crate) struct WebClient {
    base: String,
    basic_auth: Option<(String, String)>,
    bearer_token: Option<String>,
    timeout: Duration,
}

impl WebClient {
    /// A client for `base` (`http(s)://host/service-root`) with the given
    /// credentials and per-request deadline.
    pub(crate) fn new(
        base: String,
        basic_auth: Option<(String, String)>,
        bearer_token: Option<String>,
        timeout: Duration,
    ) -> Self {
        Self { base, basic_auth, bearer_token, timeout }
    }

    fn agent(&self) -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_global(Some(self.timeout))
            .http_status_as_error(false)
            .build()
            .into()
    }

    /// Applies basic auth (preferred) or a bearer token to a request.
    fn auth<B>(&self, req: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        if let Some((user, pass)) = &self.basic_auth {
            let token = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
            req.header("Authorization", format!("Basic {token}"))
        } else if let Some(token) = &self.bearer_token {
            req.header("Authorization", format!("Bearer {token}"))
        } else {
            req
        }
    }

    /// QIDO-RS series query: study-scoped when `study` is given, global
    /// otherwise. `filters` are `(tag, value)` pairs sent as radix-keyed query
    /// parameters; `include` lists the attributes to return.
    pub(crate) fn qido_series(
        &self,
        study: Option<&str>,
        filters: &[(Tag, String)],
        include: &[Tag],
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<Vec<InMemDicomObject>, WebError> {
        let url = match study {
            Some(uid) => format!("{}/studies/{uid}/series", self.base),
            None => format!("{}/series", self.base),
        };
        let mut req = self.auth(self.agent().get(&url));
        for tag in include {
            req = req.query("includefield", radix(*tag));
        }
        for (tag, value) in filters {
            req = req.query(radix(*tag), value.clone());
        }
        if let Some(limit) = limit {
            req = req.query("limit", limit.to_string());
        }
        if let Some(offset) = offset {
            req = req.query("offset", offset.to_string());
        }
        let mut resp = req.call().map_err(map_ureq_error)?;
        check_status(&resp)?;
        let ct = header_content_type(&resp).ok_or(WebError::NotJson)?;
        validate_json_content_type(&ct)?;
        let text = resp.body_mut().read_to_string().map_err(|_| WebError::Body)?;
        let objects: Vec<DicomJson<InMemDicomObject>> =
            serde_json::from_str(&text).map_err(|_| WebError::NotJson)?;
        Ok(objects.into_iter().map(DicomJson::into_inner).collect())
    }

    /// WADO-RS series retrieval: the whole Part 10 objects (metadata and pixel
    /// data) of a series, as a `multipart/related` response.
    pub(crate) fn wado_series(
        &self,
        study: &str,
        series: &str,
    ) -> Result<Vec<FileDicomObject<InMemDicomObject>>, WebError> {
        let url = format!("{}/studies/{study}/series/{series}", self.base);
        let req = self
            .auth(self.agent().get(&url))
            .header("Accept", "multipart/related; type=\"application/dicom\"");
        let mut resp = req.call().map_err(map_ureq_error)?;
        check_status(&resp)?;
        let ct = header_content_type(&resp).ok_or(WebError::NotDicom)?;
        let boundary = multipart_boundary(&ct)?;
        let body = resp.body_mut().read_to_vec().map_err(|_| WebError::Body)?;
        let parts = split_multipart(&body, &boundary)?;
        let mut objects = Vec::with_capacity(parts.len());
        for (part_type, data) in parts {
            validate_part_content_type(&part_type)?;
            let obj = dicom_object::from_reader(&data[..]).map_err(|_| WebError::NotDicom)?;
            objects.push(obj);
        }
        Ok(objects)
    }

    /// STOW-RS store: sends the Part 10 objects as a `multipart/related` body
    /// and returns the response dataset (the Store Instances Response Module,
    /// PS3.18 Annex I), which the caller checks per instance.
    pub(crate) fn stow(&self, objects: &[FileDicomObject<InMemDicomObject>]) -> Result<InMemDicomObject, WebError> {
        let url = format!("{}/studies", self.base);
        let boundary = stow_boundary();
        let mut body = Vec::new();
        for obj in objects {
            let mut buf = Vec::new();
            obj.write_all(&mut buf).map_err(|_| WebError::Request)?;
            body.extend_from_slice(format!("--{boundary}\r\nContent-Type: application/dicom\r\n\r\n").as_bytes());
            body.extend_from_slice(&buf);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        let req = self.auth(self.agent().post(&url)).header(
            "Content-Type",
            format!("multipart/related; type=\"application/dicom\"; boundary={boundary}"),
        );
        let mut resp = req.send(&body[..]).map_err(map_ureq_error)?;
        check_status(&resp)?;
        let ct = header_content_type(&resp).ok_or(WebError::NotJson)?;
        validate_json_content_type(&ct)?;
        let text = resp.body_mut().read_to_string().map_err(|_| WebError::Body)?;
        let dataset: DicomJson<InMemDicomObject> = serde_json::from_str(&text).map_err(|_| WebError::NotJson)?;
        Ok(dataset.into_inner())
    }
}

/// The radix form of a tag (`ggggeeee`), the QIDO parameter key for an attribute.
fn radix(tag: Tag) -> String {
    format!("{:04x}{:04x}", tag.group(), tag.element())
}

/// Maps a ureq transport failure to a category. Connection-class errors are
/// `Connect`; a deadline is `Timeout`; anything else is `Request`.
fn map_ureq_error(e: ureq::Error) -> WebError {
    match e {
        ureq::Error::Timeout(_) => WebError::Timeout,
        ureq::Error::Io(_) | ureq::Error::ConnectionFailed | ureq::Error::HostNotFound => WebError::Connect,
        ureq::Error::StatusCode(code) => WebError::HttpStatus(code),
        _ => WebError::Request,
    }
}

/// A non-success HTTP status is a categorized failure (the caller maps 401/403
/// to an authentication error).
fn check_status(resp: &ureq::http::Response<ureq::Body>) -> Result<(), WebError> {
    let code = resp.status().as_u16();
    if (200..300).contains(&code) {
        Ok(())
    } else {
        Err(WebError::HttpStatus(code))
    }
}

/// The response `Content-Type` header, if present and ASCII.
fn header_content_type(resp: &ureq::http::Response<ureq::Body>) -> Option<String> {
    resp.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string)
}

/// Accepts `application/json` and `application/dicom+json` (PS3.18 DICOM JSON).
fn validate_json_content_type(ct: &str) -> Result<(), WebError> {
    let essence = ct.split(';').next().unwrap_or(ct).trim().to_ascii_lowercase();
    if essence == "application/json" || essence == "application/dicom+json" {
        Ok(())
    } else {
        Err(WebError::NotJson)
    }
}

/// Accepts `application/dicom` and `application/octet-stream` WADO parts.
fn validate_part_content_type(ct: &str) -> Result<(), WebError> {
    let essence = ct.split(';').next().unwrap_or(ct).trim().to_ascii_lowercase();
    if essence == "application/dicom" || essence == "application/octet-stream" {
        Ok(())
    } else {
        Err(WebError::NotDicom)
    }
}

/// Extracts the boundary of a `multipart/related` content type; any other
/// multipart subtype is rejected.
fn multipart_boundary(ct: &str) -> Result<String, WebError> {
    let essence = ct.split(';').next().unwrap_or(ct).trim().to_ascii_lowercase();
    if essence != "multipart/related" {
        return Err(WebError::NotDicom);
    }
    for param in ct.split(';').skip(1) {
        let param = param.trim();
        if let Some(value) = param.strip_prefix("boundary=") {
            let value = value.trim().trim_matches('"');
            if !value.is_empty() {
                return Ok(value.to_string());
            }
        }
    }
    Err(WebError::NotDicom)
}

/// Splits a `multipart/related` body into `(content-type, data)` parts. Each
/// part is delimited by `--boundary`; the closing delimiter is `--boundary--`.
fn split_multipart(body: &[u8], boundary: &str) -> Result<Vec<(String, Vec<u8>)>, WebError> {
    let delimiter = format!("--{boundary}");
    let text = body;
    let mut parts = Vec::new();
    let mut rest = text;
    // Skip the preamble up to the first delimiter.
    let Some(first) = find_subslice(rest, delimiter.as_bytes()) else {
        return Err(WebError::NotDicom);
    };
    rest = &rest[first + delimiter.len()..];
    loop {
        if rest.starts_with(b"--") {
            break; // closing delimiter
        }
        let rest_trimmed = strip_leading_crlf(rest);
        let Some(header_end) = find_subslice(rest_trimmed, b"\r\n\r\n") else {
            return Err(WebError::NotDicom);
        };
        let headers = &rest_trimmed[..header_end];
        let after = &rest_trimmed[header_end + 4..];
        let Some(next) = find_subslice(after, delimiter.as_bytes()) else {
            return Err(WebError::NotDicom);
        };
        // The part data ends with the CRLF that precedes the next delimiter.
        let data = strip_trailing_crlf(&after[..next]);
        let part_type = part_content_type(headers).unwrap_or_default();
        parts.push((part_type, data.to_vec()));
        rest = &after[next + delimiter.len()..];
    }
    Ok(parts)
}

/// The `Content-Type` of one multipart part's header block.
fn part_content_type(headers: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(headers).ok()?;
    for line in text.split("\r\n") {
        if let Some(value) = line.strip_prefix("Content-Type:") {
            return Some(value.trim().to_string());
        }
        if let Some(value) = line.strip_prefix("content-type:") {
            return Some(value.trim().to_string());
        }
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn strip_leading_crlf(data: &[u8]) -> &[u8] {
    data.strip_prefix(b"\r\n").unwrap_or(data)
}

fn strip_trailing_crlf(data: &[u8]) -> &[u8] {
    data.strip_suffix(b"\r\n").unwrap_or(data)
}

/// A unique STOW multipart boundary (process id + sequence), so it cannot
/// collide with the binary DICOM payload.
fn stow_boundary() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    format!("ferrum-stow-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed))
}
