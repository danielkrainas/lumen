//! `lumen://` protocol: serves cached thumbnails and original files to the
//! webview without exposing filesystem paths or widening the asset scope.
//!
//! * `lumen://localhost/thumb/{s|l}/{id}` — thumbnail (generated on demand)
//! * `lumen://localhost/orig/{id}`        — original file (supports Range for video)

use crate::metadata::mime_for;
use crate::thumbs::Size;
use crate::Core;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;
use tauri::http::{header, Request, Response, StatusCode};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

const MAX_CHUNK: u64 = 4 * 1024 * 1024;

pub fn handle<R: Runtime>(ctx: UriSchemeContext<'_, R>, req: Request<Vec<u8>>, responder: UriSchemeResponder) {
    let Some(core) = ctx.app_handle().try_state::<Arc<Core>>().map(|s| s.inner().clone()) else {
        return responder.respond(status(StatusCode::SERVICE_UNAVAILABLE));
    };
    let path = percent_encoding::percent_decode_str(req.uri().path()).decode_utf8_lossy().to_string();
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    match segs.as_slice() {
        ["thumb", size, id] => {
            let (Some(size), Ok(id)) = (Size::parse(size), id.parse::<i64>()) else {
                return responder.respond(status(StatusCode::BAD_REQUEST));
            };
            core.thumbs.request(
                id,
                size,
                Box::new(move |bytes| {
                    responder.respond(match bytes {
                        Some(b) => Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "image/jpeg")
                            .header(header::CACHE_CONTROL, "max-age=31536000, immutable")
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .body(b)
                            .unwrap(),
                        None => status(StatusCode::NOT_FOUND),
                    })
                }),
            );
        }
        ["orig", id] => {
            let Ok(id) = id.parse::<i64>() else {
                return responder.respond(status(StatusCode::BAD_REQUEST));
            };
            let range = req.headers().get(header::RANGE).and_then(|v| v.to_str().ok()).map(str::to_string);
            std::thread::spawn(move || responder.respond(serve_original(&core, id, range.as_deref())));
        }
        _ => responder.respond(status(StatusCode::NOT_FOUND)),
    }
}

fn status(code: StatusCode) -> Response<Vec<u8>> {
    Response::builder().status(code).header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*").body(Vec::new()).unwrap()
}

fn serve_original(core: &Core, id: i64, range: Option<&str>) -> Response<Vec<u8>> {
    let row: Option<(String, String, i64)> = core
        .db
        .lock()
        .query_row("SELECT path, ext, media_type FROM media WHERE id = ?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .ok();
    let Some((path, ext, media_type)) = row else { return status(StatusCode::NOT_FOUND) };
    let Ok(mut file) = std::fs::File::open(&path) else { return status(StatusCode::NOT_FOUND) };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let builder = Response::builder()
        .header(header::CONTENT_TYPE, mime_for(&ext))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");

    let range = range.and_then(|r| parse_range(r, len));
    let range = match range {
        Some(r) => Some(r),
        // Large videos without a Range header: answer with the first chunk.
        None if media_type == 1 && len > MAX_CHUNK => Some((0, len - 1)),
        None => None,
    };

    match range {
        Some((start, end)) => {
            let end = end.min(start + MAX_CHUNK - 1).min(len.saturating_sub(1));
            let mut buf = vec![0u8; (end - start + 1) as usize];
            if file.seek(SeekFrom::Start(start)).is_err() || file.read_exact(&mut buf).is_err() {
                return status(StatusCode::RANGE_NOT_SATISFIABLE);
            }
            builder
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"))
                .header(header::CONTENT_LENGTH, buf.len())
                .body(buf)
                .unwrap()
        }
        None => {
            let mut buf = Vec::with_capacity(len as usize);
            if file.read_to_end(&mut buf).is_err() {
                return status(StatusCode::INTERNAL_SERVER_ERROR);
            }
            builder.status(StatusCode::OK).header(header::CONTENT_LENGTH, buf.len()).body(buf).unwrap()
        }
    }
}

/// Parse a single `bytes=start-end` range (suffix ranges supported).
pub fn parse_range(h: &str, len: u64) -> Option<(u64, u64)> {
    let spec = h.strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len.saturating_sub(1))
    } else {
        let s: u64 = a.parse().ok()?;
        let e: u64 = if b.is_empty() { len.saturating_sub(1) } else { b.parse().ok()? };
        (s, e.min(len.saturating_sub(1)))
    };
    (start <= end && start < len).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=200-", 100), None);
    }
}
