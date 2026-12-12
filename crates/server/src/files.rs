//! A thread's working folder over HTTP, read only: `GET /ws/files/<thread>?path=` lists a folder
//! and `GET /ws/files/<thread>/raw?path=` gives a file. Both are the signed-in owner's only, under
//! `/ws` like the chat, so that a central and a paired node relay them as they do the chat.
//!
//! The agent writes this folder, so nothing in it is trusted. [`folder`] keeps every read inside
//! it and serves regular files and directories only.

use crate::attachments::file_headers;
use crate::web::{Web, same_origin};
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use fronde_agent::attachments::sniff;
use fronde_agent::threads::ThreadId;
use fronde_protocol::{FolderListing, INLINE_IMAGE_TYPES, MAX_VIEWED_SIZE};
use serde::Deserialize;
use std::io::Read as _;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::AsyncReadExt as _;
use tokio_util::io::ReaderStream;

mod changes;
mod folder;

/// The most entries one listing holds.
const MAX_ENTRIES: usize = 5000;
/// The most bytes of a path that a request names.
const MAX_PATH: usize = 4096;

pub(crate) fn routes() -> Router<Arc<Web>> {
    Router::new()
        .route("/ws/files/{thread}", get(list))
        .route("/ws/files/{thread}/raw", get(raw))
        .route("/ws/files/{thread}/changes", get(changes::list))
        .route("/ws/files/{thread}/changes/{seq}", get(changes::turn))
}

#[derive(Deserialize)]
struct Named {
    /// The path below the working folder, parts separated by `/`; empty for the folder itself.
    #[serde(default)]
    path: String,
    /// Give the file as a download, whatever its size.
    download: Option<String>,
}

/// What one request names, once the owner may read it.
struct Target {
    data: PathBuf,
    /// The working folder below `data`.
    folder: PathBuf,
    /// The path below the working folder.
    parts: Vec<String>,
}

/// The parts of `path`, or `None` when it could name something outside the folder: an absolute
/// path, `..`, `.`, an empty part or a NUL byte. The path is decoded once, by the query string:
/// an encoded `/` is a separator here and a doubly encoded one is part of a name.
fn parts(path: &str) -> Option<Vec<String>> {
    if path.is_empty() {
        return Some(Vec::new());
    }
    if path.len() > MAX_PATH || path.contains('\0') {
        return None;
    }
    path.split('/')
        .map(|part| (!matches!(part, "" | "." | "..")).then(|| part.to_owned()))
        .collect()
}

async fn target(
    web: &Web,
    headers: &HeaderMap,
    thread: i64,
    path: &str,
) -> Result<Target, StatusCode> {
    // A browser names the origin of a request that a script of another site makes.
    if headers.contains_key(header::ORIGIN) && !same_origin(headers, web.secure_cookie) {
        return Err(StatusCode::FORBIDDEN);
    }
    if !web.signed_in(headers) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let parts = parts(path).ok_or(StatusCode::BAD_REQUEST)?;
    match web.threads.working_folder(ThreadId(thread)).await {
        Ok(Some((data, folder))) => Ok(Target {
            data,
            folder,
            parts,
        }),
        Ok(None) => Err(StatusCode::NOT_FOUND),
        Err(error) => {
            tracing::error!("cannot find the folder of thread {thread}: {error:#}");
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

async fn list(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Path(thread): Path<i64>,
    Query(Named { path, .. }): Query<Named>,
) -> Response {
    let target = match target(&web, &headers, thread, &path).await {
        Ok(target) => target,
        Err(refused) => return refused.into_response(),
    };
    let listed = blocking(move || {
        let (entries, truncated) =
            folder::list(&target.data, &target.folder, &target.parts, MAX_ENTRIES)?;
        // The agent names its folder by the real path.
        let data = std::fs::canonicalize(&target.data).unwrap_or(target.data);
        let root = data.join(&target.folder);
        Ok(FolderListing {
            root: root.to_string_lossy().into_owned(),
            entries,
            truncated,
        })
    })
    .await;
    match listed {
        Ok(listing) => ([(header::CACHE_CONTROL, "no-store")], Json(listing)).into_response(),
        Err(refused) => refused.into_response(),
    }
}

/// A file's bytes, from the type that they show and not from its name.
enum Served {
    /// A file that the page shows: an image or text, whole.
    Shown(&'static str, Vec<u8>),
    /// A binary file that the page offers as a download, whole.
    Binary(Vec<u8>),
    /// Any file, as a download: its first `size` bytes.
    Download(std::fs::File, u64),
}

async fn raw(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Path(thread): Path<i64>,
    Query(Named { path, download }): Query<Named>,
) -> Response {
    let target = match target(&web, &headers, thread, &path).await {
        Ok(target) => target,
        Err(refused) => return refused.into_response(),
    };
    let Some(name) = target.parts.last().cloned() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let served = blocking(move || {
        let (file, size) = folder::open(&target.data, &target.folder, &target.parts)?;
        if download.is_some() {
            return Ok(Served::Download(file, size));
        }
        if size > MAX_VIEWED_SIZE {
            return Err(folder::Refused::TooLarge);
        }
        let mut bytes = Vec::new();
        file.take(MAX_VIEWED_SIZE + 1).read_to_end(&mut bytes)?;
        // The agent may write the file while it is read.
        if bytes.len() as u64 > MAX_VIEWED_SIZE {
            return Err(folder::Refused::TooLarge);
        }
        let media_type = match sniff(&bytes, bytes.len() as u64) {
            _ if bytes.is_empty() => "text/plain; charset=utf-8",
            "text/plain" => "text/plain; charset=utf-8",
            image if INLINE_IMAGE_TYPES.contains(&image) => image,
            _ => return Ok(Served::Binary(bytes)),
        };
        Ok(Served::Shown(media_type, bytes))
    })
    .await;
    let (media_type, shown, length, body) = match served {
        Ok(Served::Shown(media_type, bytes)) => {
            (media_type, "inline", bytes.len() as u64, Body::from(bytes))
        }
        Ok(Served::Binary(bytes)) => (
            "application/octet-stream",
            "attachment",
            bytes.len() as u64,
            Body::from(bytes),
        ),
        Ok(Served::Download(file, size)) => {
            let file = tokio::fs::File::from_std(file).take(size);
            let body = Body::from_stream(ReaderStream::new(file));
            ("application/octet-stream", "attachment", size, body)
        }
        Err(refused) => return refused.into_response(),
    };
    (
        file_headers(media_type, shown, &name, length, "no-store"),
        [(
            HeaderName::from_static("cross-origin-resource-policy"),
            HeaderValue::from_static("same-origin"),
        )],
        body,
    )
        .into_response()
}

/// Runs `work` away from the server's threads, and answers its refusal.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, folder::Refused> + Send + 'static,
) -> Result<T, StatusCode> {
    let refused = match tokio::task::spawn_blocking(work).await {
        Ok(Ok(done)) => return Ok(done),
        Ok(Err(refused)) => refused,
        Err(error) => folder::Refused::Failed(std::io::Error::other(error)),
    };
    Err(match refused {
        folder::Refused::NotFound => StatusCode::NOT_FOUND,
        folder::Refused::Special => StatusCode::FORBIDDEN,
        folder::Refused::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        folder::Refused::Failed(error) => {
            tracing::warn!("cannot read a thread's folder: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_that_could_leave_the_folder_is_refused() {
        assert_eq!(parts(""), Some(Vec::new()));
        assert_eq!(
            parts("a/b c.md"),
            Some(vec!["a".to_owned(), "b c.md".to_owned()])
        );
        // Not decoded again: this is a file name.
        assert_eq!(parts("..%2Fx"), Some(vec!["..%2Fx".to_owned()]));
        for path in [
            "..",
            "../x",
            "a/../x",
            "a/..",
            ".",
            "./a",
            "/",
            "/etc/passwd",
            "a//b",
            "a/",
            "a\0b",
        ] {
            assert_eq!(parts(path), None, "{path:?}");
        }
        assert_eq!(parts(&"a".repeat(MAX_PATH + 1)), None);
    }
}
