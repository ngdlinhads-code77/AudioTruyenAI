use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

static BGM_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadEntry {
    pub pid: u64,
    pub aid: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomBgmEntry {
    pub id: String,
    pub title: String,
    pub ext: String,
    pub bytes: u64,
}

pub struct LocalStorage {
    base_dir: PathBuf,
    state_file: PathBuf,
    downloads_dir: PathBuf,
    bgm_dir: PathBuf,
    bgm_index_file: PathBuf,
    state_lock: Mutex<()>,
    bgm_lock: Mutex<()>,
}

impl LocalStorage {
    pub fn new() -> Result<Self, String> {
        let base_dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
                    .unwrap_or_else(|| PathBuf::from("."))
            })
            .join("AudioTruyenAI");
        Self::with_base_dir(base_dir)
    }

    pub fn with_base_dir(base_dir: PathBuf) -> Result<Self, String> {
        let downloads_dir = base_dir.join("downloads");
        fs::create_dir_all(&downloads_dir)
            .map_err(|e| format!("Không tạo được thư mục dữ liệu: {e}"))?;

        let bgm_dir = base_dir.join("bgm");
        fs::create_dir_all(&bgm_dir)
            .map_err(|e| format!("Không tạo được thư mục nhạc nền: {e}"))?;

        let state_file = base_dir.join("state.json");
        let bgm_index_file = bgm_dir.join("index.json");
        Ok(Self {
            base_dir,
            state_file,
            downloads_dir,
            bgm_dir,
            bgm_index_file,
            state_lock: Mutex::new(()),
            bgm_lock: Mutex::new(()),
        })
    }

    #[allow(dead_code)]
    pub fn webview_dir(&self) -> PathBuf {
        let dir = self.base_dir.join("webview2");
        let _ = fs::create_dir_all(&dir);
        dir
    }

    pub fn downloads_dir(&self) -> &Path {
        &self.downloads_dir
    }

    pub fn track_path(&self, pid: u64, aid: u64) -> PathBuf {
        self.downloads_dir
            .join(pid.to_string())
            .join(format!("{aid}.mp3"))
    }

    pub async fn read_state(&self) -> Value {
        let _guard = self.state_lock.lock().await;
        match tokio::fs::read_to_string(&self.state_file).await {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|_| json!({})),
            Err(_) => json!({}),
        }
    }

    pub async fn write_state(&self, value: &Value) -> Result<(), String> {
        let _guard = self.state_lock.lock().await;
        let text = serde_json::to_string_pretty(value)
            .map_err(|e| format!("Lỗi serialize trạng thái: {e}"))?;
        let tmp = self.base_dir.join("state.json.tmp");
        tokio::fs::write(&tmp, text)
            .await
            .map_err(|e| format!("Lỗi ghi trạng thái tạm: {e}"))?;
        tokio::fs::rename(&tmp, &self.state_file)
            .await
            .map_err(|e| format!("Lỗi lưu trạng thái: {e}"))?;
        Ok(())
    }

    pub async fn list_downloads(&self) -> Vec<DownloadEntry> {
        let dir = self.downloads_dir.clone();
        tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            let Ok(playlists) = fs::read_dir(&dir) else {
                return out;
            };
            for p_entry in playlists.flatten() {
                let p_path = p_entry.path();
                if !p_path.is_dir() {
                    continue;
                }
                let Some(pid) = p_entry
                    .file_name()
                    .to_str()
                    .and_then(|s| s.parse::<u64>().ok())
                else {
                    continue;
                };
                let Ok(tracks) = fs::read_dir(&p_path) else {
                    continue;
                };
                for t_entry in tracks.flatten() {
                    let t_path = t_entry.path();
                    if !t_path.is_file() {
                        continue;
                    }
                    let Some(stem) = t_path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    let ext_ok = t_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
                    if !ext_ok {
                        continue;
                    }
                    if let Ok(aid) = stem.parse::<u64>() {
                        if let Ok(meta) = t_entry.metadata() {
                            out.push(DownloadEntry {
                                pid,
                                aid,
                                bytes: meta.len(),
                            });
                        }
                    }
                }
            }
            out
        })
        .await
        .unwrap_or_default()
    }

    pub async fn delete_download(&self, pid: u64, aid: Option<u64>) -> Result<(), String> {
        match aid {
            Some(a) => {
                let p = self.track_path(pid, a);
                if tokio::fs::try_exists(&p).await.unwrap_or(false) {
                    tokio::fs::remove_file(&p)
                        .await
                        .map_err(|e| format!("Không xoá được tệp: {e}"))?;
                }
            }
            None => {
                let dir = self.downloads_dir.join(pid.to_string());
                if tokio::fs::try_exists(&dir).await.unwrap_or(false) {
                    tokio::fs::remove_dir_all(&dir)
                        .await
                        .map_err(|e| format!("Không xoá được thư mục playlist: {e}"))?;
                }
            }
        }
        Ok(())
    }

    pub async fn clear_all_downloads(&self) -> Result<(), String> {
        let dir = self.downloads_dir.clone();
        if tokio::fs::try_exists(&dir).await.unwrap_or(false) {
            tokio::fs::remove_dir_all(&dir)
                .await
                .map_err(|e| format!("Không xoá được thư mục tải: {e}"))?;
        }
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| format!("Không tạo lại được thư mục tải: {e}"))?;
        Ok(())
    }

    fn read_bgm_index_sync(&self) -> Vec<CustomBgmEntry> {
        let Ok(raw) = fs::read_to_string(&self.bgm_index_file) else {
            return Vec::new();
        };
        serde_json::from_str::<Vec<CustomBgmEntry>>(&raw).unwrap_or_default()
    }

    async fn write_bgm_index(&self, items: &[CustomBgmEntry]) -> Result<(), String> {
        let text = serde_json::to_string_pretty(items)
            .map_err(|e| format!("Lỗi serialize danh sách nhạc nền: {e}"))?;
        let tmp = self.bgm_dir.join("index.json.tmp");
        tokio::fs::write(&tmp, text)
            .await
            .map_err(|e| format!("Lỗi ghi danh sách nhạc nền tạm: {e}"))?;
        tokio::fs::rename(&tmp, &self.bgm_index_file)
            .await
            .map_err(|e| format!("Lỗi lưu danh sách nhạc nền: {e}"))?;
        Ok(())
    }

    pub async fn list_custom_bgm(&self) -> Vec<CustomBgmEntry> {
        let _guard = self.bgm_lock.lock().await;
        self.read_bgm_index_sync()
            .into_iter()
            .filter(|e| self.bgm_dir.join(format!("{}.{}", e.id, e.ext)).is_file())
            .collect()
    }

    pub async fn save_custom_bgm(&self, raw_name: &str, data: &[u8]) -> Result<CustomBgmEntry, String> {
        if data.is_empty() {
            return Err("Tệp nhạc rỗng".to_string());
        }
        let file_name = Path::new(raw_name)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("track.mp3");
        let ext = Path::new(file_name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_else(|| "mp3".to_string());
        if !matches!(ext.as_str(), "mp3" | "wav" | "ogg" | "m4a" | "aac" | "flac" | "webm") {
            return Err(format!("Định dạng .{ext} chưa được hỗ trợ (hỗ trợ mp3, wav, ogg, m4a, aac, flac)"));
        }

        let title_stem = Path::new(file_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Nhạc nền tùy chỉnh");

        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let seq = BGM_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("u_{ms}_{seq}");

        let _guard = self.bgm_lock.lock().await;
        tokio::fs::create_dir_all(&self.bgm_dir)
            .await
            .map_err(|e| format!("Không tạo được thư mục nhạc nền: {e}"))?;

        let dest = self.bgm_dir.join(format!("{id}.{ext}"));
        tokio::fs::write(&dest, data)
            .await
            .map_err(|e| format!("Không lưu được tệp nhạc nền: {e}"))?;

        let entry = CustomBgmEntry {
            id,
            title: title_stem.to_string(),
            ext,
            bytes: data.len() as u64,
        };
        let mut list = self.read_bgm_index_sync();
        list.retain(|x| self.bgm_dir.join(format!("{}.{}", x.id, x.ext)).is_file());
        list.push(entry.clone());
        self.write_bgm_index(&list).await?;
        Ok(entry)
    }

    pub async fn custom_bgm_file(&self, id: &str) -> Option<(PathBuf, &'static str)> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return None;
        }
        let _guard = self.bgm_lock.lock().await;
        let list = self.read_bgm_index_sync();
        let entry = list.into_iter().find(|e| e.id == id)?;
        let path = self.bgm_dir.join(format!("{}.{}", entry.id, entry.ext));
        if !path.is_file() {
            return None;
        }
        let mime = match entry.ext.as_str() {
            "wav" => "audio/wav",
            "ogg" => "audio/ogg",
            "m4a" => "audio/mp4",
            "aac" => "audio/aac",
            "flac" => "audio/flac",
            "webm" => "audio/webm",
            _ => "audio/mpeg",
        };
        Some((path, mime))
    }

    pub async fn delete_custom_bgm(&self, id: &str) -> Result<(), String> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err("Mã bài nhạc không hợp lệ".to_string());
        }
        let _guard = self.bgm_lock.lock().await;
        let mut list = self.read_bgm_index_sync();
        if let Some(pos) = list.iter().position(|e| e.id == id) {
            let entry = list.remove(pos);
            let path = self.bgm_dir.join(format!("{}.{}", entry.id, entry.ext));
            if tokio::fs::try_exists(&path).await.unwrap_or(false) {
                tokio::fs::remove_file(&path)
                    .await
                    .map_err(|e| format!("Không xoá được tệp nhạc: {e}"))?;
            }
            self.write_bgm_index(&list).await?;
        }
        Ok(())
    }
}
