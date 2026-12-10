pub mod server;
pub mod storage;

use std::ffi::CStr;
use std::os::raw::c_char;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

static SERVER_PORT: OnceLock<Result<u16, String>> = OnceLock::new();

/// Starts the embedded Axum server once and returns its bound localhost port.
pub fn ensure_server_started(base_dir: Option<PathBuf>) -> Result<u16, String> {
    SERVER_PORT
        .get_or_init(|| {
            let storage = match base_dir {
                Some(dir) => storage::LocalStorage::with_base_dir(dir)?,
                None => storage::LocalStorage::new()?,
            };
            let storage = Arc::new(storage);
            let (tx, rx) = std::sync::mpsc::channel::<Result<u16, String>>();

            std::thread::spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = tx.send(Err(format!("Không tạo được Tokio runtime: {e}")));
                        return;
                    }
                };
                rt.block_on(async move {
                    let res = server::start_server(storage).await;
                    let is_ok = res.is_ok();
                    let _ = tx.send(res);
                    if is_ok {
                        std::future::pending::<()>().await;
                    }
                });
            });

            rx.recv()
                .map_err(|e| format!("Lỗi khởi động máy chủ nội bộ: {e}"))?
        })
        .clone()
}

/// C-ABI entrypoint used by the iOS Swift host to launch the local HTTP backend.
/// Returns the bound port (`> 0`) on success, or `-1` on failure.
#[no_mangle]
pub extern "C" fn audiotruyen_start_server(base_dir: *const c_char) -> i32 {
    let dir = if base_dir.is_null() {
        None
    } else {
        // SAFETY: Caller passes a valid NUL-terminated UTF-8 path string or NULL.
        unsafe { CStr::from_ptr(base_dir) }
            .to_str()
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
    };

    match ensure_server_started(dir) {
        Ok(port) => i32::from(port),
        Err(_) => -1,
    }
}
