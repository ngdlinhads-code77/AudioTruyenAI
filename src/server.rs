use crate::storage::LocalStorage;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bytes::Bytes;
use futures_util::StreamExt;
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::SeekFrom;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

const UPSTREAM_RPC: &str = "http://api-doctruyen.bachhaidang.name.vn/user-api";
const INDEX_HTML: &str = include_str!("../assets/index.html");
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
const BGM_TRACK_1: &[u8] = include_bytes!("../assets/bgm/track1.mp3");
const BGM_TRACK_2: &[u8] = include_bytes!("../assets/bgm/track2.mp3");
const BGM_TRACK_3: &[u8] = include_bytes!("../assets/bgm/track3.mp3");

const BUILTIN_BGM: [(&str, &str, &[u8]); 3] = [
    ("builtin-1", "Bài 1 · 兰亭序 (DJ版)", BGM_TRACK_1),
    ("builtin-2", "Bài 2 · 琵琶曲 (DJ筱轩版)", BGM_TRACK_2),
    ("builtin-3", "Bài 3 · 兰亭序 x 麒麟 (DJ版)", BGM_TRACK_3),
];

#[derive(Clone)]
pub struct AppState {
    pub rpc_client: Client,
    pub media_client: Client,
    pub storage: Arc<LocalStorage>,
}

#[derive(Deserialize)]
pub struct MediaQuery {
    pub url: Option<String>,
    pub pid: Option<u64>,
    pub aid: Option<u64>,
    pub online: Option<u8>,
}

#[derive(Deserialize)]
pub struct DownloadRequest {
    pub pid: u64,
    pub aid: u64,
    pub url: String,
}

#[derive(Deserialize)]
pub struct DeleteDownloadQuery {
    pub pid: u64,
    pub aid: Option<u64>,
}

#[derive(Deserialize)]
pub struct UploadBgmQuery {
    pub name: Option<String>,
}

pub async fn start_server(storage: Arc<LocalStorage>) -> Result<u16, String> {
    let rpc_client = Client::builder()
        .user_agent("okhttp/4.12.0")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("Không khởi tạo được HTTP client RPC: {e}"))?;

    // Media client không đặt timeout tổng để stream/tải file dài nhiều giờ không bị ngắt ở giây thứ 60.
    let media_client = Client::builder()
        .user_agent("okhttp/4.12.0")
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| format!("Không khởi tạo được HTTP client media: {e}"))?;

    let state = AppState {
        rpc_client,
        media_client,
        storage,
    };

    let app = Router::new()
        .route("/", get(serve_index))
        .route("/icon.png", get(serve_icon))
        .route("/api/rpc", post(proxy_rpc))
        .route("/api/media", get(proxy_media))
        .route("/api/local/state", get(get_state).post(save_state))
        .route(
            "/api/local/downloads",
            get(list_downloads).delete(clear_downloads),
        )
        .route(
            "/api/local/download",
            post(download_track).delete(delete_download),
        )
        .route("/api/bgm/builtin/{id}", get(serve_builtin_bgm))
        .route(
            "/api/local/bgm",
            get(list_bgm).post(upload_bgm).layer(DefaultBodyLimit::max(100 * 1024 * 1024)),
        )
        .route("/api/local/bgm/{id}", get(serve_custom_bgm).delete(delete_custom_bgm))
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Không bind được cổng nội bộ: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Không lấy được cổng nội bộ: {e}"))?
        .port();

    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    Ok(port)
}

async fn serve_index() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        INDEX_HTML,
    )
}

async fn serve_icon() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "image/png")], ICON_PNG)
}

async fn proxy_rpc(State(state): State<AppState>, Json(payload): Json<Value>) -> Response {
    match state
        .rpc_client
        .post(UPSTREAM_RPC)
        .json(&payload)
        .send()
        .await
    {
        Ok(resp) => {
            let status = StatusCode::from_u16(resp.status().as_u16())
                .unwrap_or(StatusCode::BAD_GATEWAY);
            match resp.text().await {
                Ok(text) => (
                    status,
                    [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                    text,
                )
                    .into_response(),
                Err(e) => (
                    StatusCode::BAD_GATEWAY,
                    Json(json!({ "Status": -1, "Data": format!("Lỗi đọc phản hồi: {e}") })),
                )
                    .into_response(),
            }
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "Status": -1, "Data": format!("Không thể kết nối máy chủ: {e}") })),
        )
            .into_response(),
    }
}

fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || ((v6.segments()[0] & 0xfe00) == 0xfc00)
                || ((v6.segments()[0] & 0xffc0) == 0xfe80)
        }
    }
}

fn is_allowed_media_url(raw: &str) -> Result<Url, String> {
    let parsed = Url::parse(raw).map_err(|_| "URL media không hợp lệ".to_string())?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err("Chỉ hỗ trợ HTTP/HTTPS".to_string());
    }
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    if host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return Err("Host media không hợp lệ".to_string());
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        if is_private_or_loopback_ip(ip) {
            return Err("Không cho phép truy cập địa chỉ nội bộ".to_string());
        }
    }
    Ok(parsed)
}

fn parse_byte_range(range_hdr: &str, total: u64) -> Option<(u64, u64)> {
    let spec = range_hdr.strip_prefix("bytes=")?;
    let (start_s, end_s) = spec.split_once('-')?;
    if total == 0 {
        return None;
    }
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        return Some((start, total - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    let end: u64 = if end_s.is_empty() {
        total - 1
    } else {
        end_s.parse::<u64>().ok()?.min(total - 1)
    };
    if start > end || start >= total {
        return None;
    }
    Some((start, end))
}

async fn serve_local_audio(
    path: &Path,
    content_type: &'static str,
    headers: &HeaderMap,
) -> Response {
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(meta) = file.metadata().await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let total = meta.len();
    if total == 0 {
        return StatusCode::NOT_FOUND.into_response();
    }

    let raw_range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let (status, start, end) = match raw_range {
        Some(spec) => match parse_byte_range(spec, total) {
            Some((s, e)) => (StatusCode::PARTIAL_CONTENT, s, e),
            None => {
                let mut resp = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
                if let Ok(v) = HeaderValue::from_str(&format!("bytes */{total}")) {
                    resp.headers_mut().insert(header::CONTENT_RANGE, v);
                }
                return resp;
            }
        },
        None => (StatusCode::OK, 0, total - 1),
    };
    let len = end - start + 1;

    if start > 0 && file.seek(SeekFrom::Start(start)).await.is_err() {
        return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
    }

    let stream = futures_util::stream::unfold((file, len), |(mut f, rem)| async move {
        if rem == 0 {
            return None;
        }
        let to_read = rem.min(64 * 1024) as usize;
        let mut buf = vec![0u8; to_read];
        match f.read(&mut buf).await {
            Ok(0) | Err(_) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<Bytes, std::io::Error>(Bytes::from(buf)), (f, rem - n as u64)))
            }
        }
    });

    let mut resp = Response::new(Body::from_stream(stream));
    *resp.status_mut() = status;
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(v) = HeaderValue::from_str(&len.to_string()) {
        h.insert(header::CONTENT_LENGTH, v);
    }
    if status == StatusCode::PARTIAL_CONTENT {
        if let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{end}/{total}")) {
            h.insert(header::CONTENT_RANGE, v);
        }
    }
    resp
}

fn serve_bytes_with_range(
    data: &'static [u8],
    content_type: &'static str,
    headers: &HeaderMap,
) -> Response {
    let total = data.len() as u64;
    if total == 0 {
        return StatusCode::NOT_FOUND.into_response();
    }
    let raw_range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let (status, start, end) = match raw_range {
        Some(spec) => match parse_byte_range(spec, total) {
            Some((s, e)) => (StatusCode::PARTIAL_CONTENT, s, e),
            None => {
                let mut resp = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
                if let Ok(v) = HeaderValue::from_str(&format!("bytes */{total}")) {
                    resp.headers_mut().insert(header::CONTENT_RANGE, v);
                }
                return resp;
            }
        },
        None => (StatusCode::OK, 0, total - 1),
    };
    let slice = &data[start as usize..=end as usize];
    let len = slice.len();
    let mut resp = Response::new(Body::from(Bytes::from_static(slice)));
    *resp.status_mut() = status;
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(v) = HeaderValue::from_str(&len.to_string()) {
        h.insert(header::CONTENT_LENGTH, v);
    }
    if status == StatusCode::PARTIAL_CONTENT {
        if let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{end}/{total}")) {
            h.insert(header::CONTENT_RANGE, v);
        }
    }
    resp
}

async fn serve_local_mp3(path: &Path, headers: &HeaderMap) -> Response {
    serve_local_audio(path, "audio/mpeg", headers).await
}

async fn proxy_media(
    State(state): State<AppState>,
    Query(query): Query<MediaQuery>,
    headers: HeaderMap,
) -> Response {
    if query.online.unwrap_or(0) == 0 {
        if let (Some(pid), Some(aid)) = (query.pid, query.aid) {
            let local = state.storage.track_path(pid, aid);
            if let Ok(meta) = tokio::fs::metadata(&local).await {
                if meta.is_file() && meta.len() > 0 {
                    return serve_local_mp3(&local, &headers).await;
                }
            }
        }
    }

    let Some(raw_url) = query.url else {
        return (StatusCode::BAD_REQUEST, "Thiếu URL media").into_response();
    };
    let Ok(url) = is_allowed_media_url(&raw_url) else {
        return (StatusCode::FORBIDDEN, "URL media không hợp lệ").into_response();
    };

    let mut req = state.media_client.get(url);
    if let Some(range) = headers.get(header::RANGE) {
        req = req.header(header::RANGE, range.clone());
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return (StatusCode::BAD_GATEWAY, format!("Lỗi tải media: {e}")).into_response();
        }
    };

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut out_headers = HeaderMap::new();
    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
        header::CACHE_CONTROL,
    ] {
        if let Some(val) = resp.headers().get(&name) {
            out_headers.insert(name, val.clone());
        }
    }
    if !out_headers.contains_key(header::ACCEPT_RANGES) {
        out_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }

    let stream = resp
        .bytes_stream()
        .map(|chunk| chunk.map_err(std::io::Error::other));
    let mut out = Response::new(Body::from_stream(stream));
    *out.status_mut() = status;
    *out.headers_mut() = out_headers;
    out
}

async fn get_state(State(state): State<AppState>) -> Json<Value> {
    Json(state.storage.read_state().await)
}

async fn save_state(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    match state.storage.write_state(&body).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        ),
    }
}

async fn list_downloads(State(state): State<AppState>) -> Json<Value> {
    let entries = state.storage.list_downloads().await;
    let total_bytes: u64 = entries.iter().map(|e| e.bytes).sum();
    Json(json!({
        "entries": entries,
        "totalBytes": total_bytes,
        "folder": state.storage.downloads_dir().to_string_lossy(),
    }))
}

async fn download_track(
    State(state): State<AppState>,
    Json(body): Json<DownloadRequest>,
) -> (StatusCode, Json<Value>) {
    let url = match is_allowed_media_url(&body.url) {
        Ok(u) => u,
        Err(e) => return (StatusCode::FORBIDDEN, Json(json!({ "ok": false, "error": e }))),
    };

    let dest = state.storage.track_path(body.pid, body.aid);
    if let Some(parent) = dest.parent() {
        if let Err(e) = tokio::fs::create_dir_all(parent).await {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": format!("Lỗi tạo thư mục: {e}") })),
            );
        }
    }

    let part = dest.with_extension("mp3.part");
    let resp = match state.media_client.get(url).send().await {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "ok": false, "error": format!("Lỗi tải về: {e}") })),
            )
        }
    };

    if !resp.status().is_success() {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": format!("Máy chủ trả mã {}", resp.status()) })),
        );
    }

    let mut file = match tokio::fs::File::create(&part).await {
        Ok(f) => f,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": format!("Không tạo được tệp tạm: {e}") })),
            )
        }
    };

    let mut total: u64 = 0;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(bytes) => {
                if let Err(e) = file.write_all(&bytes).await {
                    let _ = tokio::fs::remove_file(&part).await;
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "ok": false, "error": format!("Lỗi ghi tệp: {e}") })),
                    );
                }
                total += bytes.len() as u64;
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&part).await;
                return (
                    StatusCode::BAD_GATEWAY,
                    Json(json!({ "ok": false, "error": format!("Đứt kết nối khi tải: {e}") })),
                );
            }
        }
    }

    if total == 0 {
        let _ = tokio::fs::remove_file(&part).await;
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": "Tệp audio trả về rỗng (0 byte)" })),
        );
    }

    if let Err(e) = file.flush().await {
        let _ = tokio::fs::remove_file(&part).await;
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": format!("Lỗi flush tệp: {e}") })),
        );
    }
    drop(file);

    if let Err(e) = tokio::fs::rename(&part, &dest).await {
        let _ = tokio::fs::remove_file(&part).await;
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": format!("Lỗi lưu tệp hoàn tất: {e}") })),
        );
    }

    (StatusCode::OK, Json(json!({ "ok": true, "bytes": total })))
}

async fn delete_download(
    State(state): State<AppState>,
    Query(query): Query<DeleteDownloadQuery>,
) -> (StatusCode, Json<Value>) {
    match state.storage.delete_download(query.pid, query.aid).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        ),
    }
}

async fn clear_downloads(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    match state.storage.clear_all_downloads().await {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        ),
    }
}

async fn list_bgm(State(state): State<AppState>) -> Json<Value> {
    let mut tracks: Vec<Value> = BUILTIN_BGM
        .iter()
        .map(|(id, title, bytes)| {
            json!({
                "id": id,
                "title": title,
                "url": format!("/api/bgm/builtin/{id}"),
                "bytes": bytes.len(),
                "builtin": true,
            })
        })
        .collect();

    for c in state.storage.list_custom_bgm().await {
        tracks.push(json!({
            "id": c.id,
            "title": c.title,
            "url": format!("/api/local/bgm/{}", c.id),
            "bytes": c.bytes,
            "builtin": false,
        }));
    }

    Json(json!({ "tracks": tracks }))
}

async fn serve_builtin_bgm(AxumPath(id): AxumPath<String>, headers: HeaderMap) -> Response {
    for (bid, _, bytes) in BUILTIN_BGM {
        if bid == id {
            return serve_bytes_with_range(bytes, "audio/mpeg", &headers);
        }
    }
    StatusCode::NOT_FOUND.into_response()
}

async fn upload_bgm(
    State(state): State<AppState>,
    Query(query): Query<UploadBgmQuery>,
    body: Bytes,
) -> (StatusCode, Json<Value>) {
    let name = query.name.unwrap_or_else(|| "track.mp3".to_string());
    match state.storage.save_custom_bgm(&name, &body).await {
        Ok(entry) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "track": {
                    "id": entry.id,
                    "title": entry.title,
                    "url": format!("/api/local/bgm/{}", entry.id),
                    "bytes": entry.bytes,
                    "builtin": false,
                }
            })),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        ),
    }
}

async fn serve_custom_bgm(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    let Some((path, mime)) = state.storage.custom_bgm_file(&id).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    serve_local_audio(&path, mime, &headers).await
}

async fn delete_custom_bgm(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> (StatusCode, Json<Value>) {
    match state.storage.delete_custom_bgm(&id).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        ),
    }
}
