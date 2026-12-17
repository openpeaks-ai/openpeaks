use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use super::SpeechError;

pub const MODEL_FILE_NAME: &str = "ggml-small.bin";
pub const MODEL_DISPLAY_NAME: &str = "Whisper Small (multilingual)";
pub const MODEL_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin";
pub const MODEL_FALLBACK_URL: &str =
    "https://huggingface.co/ggml-org/whisper.cpp/resolve/main/ggml-small.bin";
pub const MODEL_SIZE: u64 = 487_601_967;
pub const MODEL_SHA256: &str = "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b";

const HASH_CHUNK_SIZE: usize = 64 * 1024;

static PART_COUNTER: AtomicU64 = AtomicU64::new(0);

/// App-owned store for the single pinned Whisper model.
#[derive(Debug, Clone)]
pub struct ModelStore {
    dir: PathBuf,
}

impl ModelStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn model_path(&self) -> PathBuf {
        self.dir.join(MODEL_FILE_NAME)
    }

    /// A completed model is present at its expected byte size.
    pub fn is_downloaded(&self) -> bool {
        std::fs::metadata(self.model_path())
            .map(|metadata| metadata.is_file() && metadata.len() == MODEL_SIZE)
            .unwrap_or(false)
    }
}

fn unique_part_path(dir: &Path) -> PathBuf {
    let counter = PART_COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(
        "{MODEL_FILE_NAME}.{}.{counter}.part",
        std::process::id()
    ))
}

fn cancelled_download_error() -> SpeechError {
    SpeechError::download("Whisper model download was cancelled.")
}

/// Hash a file with SHA-256, optionally stopping between chunks when cancelled.
pub fn sha256_file(path: &Path, cancel: Option<&CancellationToken>) -> Result<String, SpeechError> {
    let file = File::open(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            SpeechError::model_missing()
        } else {
            SpeechError::io(format!("Could not open the Whisper model file: {err}"))
        }
    })?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; HASH_CHUNK_SIZE];
    loop {
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err(cancelled_download_error());
        }
        let read = reader.read(&mut buffer).map_err(|err| {
            SpeechError::io(format!("Could not read the Whisper model file: {err}"))
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Verify a model file's exact size and SHA-256 before it is used for inference.
pub fn validate_model_file(
    path: &Path,
    expected_size: u64,
    expected_sha256: &str,
) -> Result<(), SpeechError> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(SpeechError::model_missing());
        }
        Err(err) => {
            return Err(SpeechError::io(format!(
                "Could not inspect the Whisper model file: {err}"
            )));
        }
    };
    if !metadata.is_file() {
        return Err(SpeechError::checksum(
            "The Whisper model path is not a file.",
        ));
    }
    if metadata.len() != expected_size {
        return Err(SpeechError::checksum(format!(
            "Whisper model size mismatch: expected {expected_size} bytes, found {}.",
            metadata.len()
        )));
    }
    let digest = sha256_file(path, None)?;
    if !digest.eq_ignore_ascii_case(expected_sha256) {
        return Err(SpeechError::checksum(format!(
            "Whisper model checksum mismatch: expected {expected_sha256}, found {digest}."
        )));
    }
    Ok(())
}

/// Verify a `.part` download and atomically rename it to `final_path`.
///
/// On any failure or cancellation only the `.part` file is removed; an existing
/// final model file is left untouched.
pub fn commit_part_file(
    part: &Path,
    final_path: &Path,
    expected_size: u64,
    expected_sha256: &str,
    cancel: Option<&CancellationToken>,
) -> Result<(), SpeechError> {
    let verified = verify_part(part, expected_size, expected_sha256, cancel);
    if let Err(err) = verified {
        let _ = std::fs::remove_file(part);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(part, final_path) {
        let _ = std::fs::remove_file(part);
        return Err(SpeechError::io(format!(
            "Could not finalize the Whisper model download: {err}"
        )));
    }
    Ok(())
}

fn verify_part(
    part: &Path,
    expected_size: u64,
    expected_sha256: &str,
    cancel: Option<&CancellationToken>,
) -> Result<(), SpeechError> {
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err(cancelled_download_error());
    }
    let metadata = std::fs::metadata(part)
        .map_err(|err| SpeechError::io(format!("Could not inspect the partial download: {err}")))?;
    if metadata.len() != expected_size {
        return Err(SpeechError::checksum(format!(
            "Downloaded Whisper model size mismatch: expected {expected_size} bytes, found {}.",
            metadata.len()
        )));
    }
    let digest = sha256_file(part, cancel)?;
    if !digest.eq_ignore_ascii_case(expected_sha256) {
        return Err(SpeechError::checksum(format!(
            "Downloaded Whisper model checksum mismatch: expected {expected_sha256}, found {digest}."
        )));
    }
    Ok(())
}

struct PartFileGuard {
    path: PathBuf,
    armed: bool,
}

impl PartFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PartFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Download the pinned Whisper model to a unique `.part` file, verify it, and
/// atomically commit it. The pinned URL is tried first; an unavailable pinned
/// URL falls back to the alternate Hugging Face repository.
pub async fn download_model(
    store: &ModelStore,
    progress: &AtomicU64,
    cancel: &CancellationToken,
) -> Result<(), SpeechError> {
    tokio::fs::create_dir_all(store.dir())
        .await
        .map_err(|err| {
            SpeechError::io(format!(
                "Could not create the Whisper model directory: {err}"
            ))
        })?;

    let part_path = unique_part_path(store.dir());
    let mut guard = PartFileGuard::new(part_path.clone());
    progress.store(0, Ordering::SeqCst);

    let client = reqwest::Client::builder()
        .user_agent(concat!("OpenPeaks-Coach/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|err| {
            SpeechError::download(format!("Could not initialize the model download: {err}"))
        })?;

    let urls = [MODEL_URL, MODEL_FALLBACK_URL];
    let mut last_error = None;
    for (index, url) in urls.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(cancelled_download_error());
        }
        let _ = tokio::fs::remove_file(&part_path).await;
        progress.store(0, Ordering::SeqCst);

        match download_from_url(&client, url, &part_path, progress, cancel).await {
            Ok(()) => {
                let part_for_commit = part_path.clone();
                let final_path = store.model_path();
                let cancel_for_commit = cancel.clone();
                let verified = tokio::task::spawn_blocking(move || {
                    commit_part_file(
                        &part_for_commit,
                        &final_path,
                        MODEL_SIZE,
                        MODEL_SHA256,
                        Some(&cancel_for_commit),
                    )
                })
                .await
                .map_err(|err| {
                    SpeechError::download(format!("Could not verify the Whisper model: {err}"))
                })?;

                match verified {
                    Ok(()) => {
                        guard.disarm();
                        return Ok(());
                    }
                    Err(err) => {
                        let _ = tokio::fs::remove_file(&part_path).await;
                        progress.store(0, Ordering::SeqCst);
                        return Err(err);
                    }
                }
            }
            Err(err) => {
                let _ = tokio::fs::remove_file(&part_path).await;
                progress.store(0, Ordering::SeqCst);
                if cancel.is_cancelled() {
                    return Err(err);
                }
                let has_fallback = index + 1 < urls.len();
                if err.code() == "download" && has_fallback {
                    last_error = Some(err);
                    continue;
                }
                return Err(err);
            }
        }
    }

    Err(last_error.unwrap_or_else(|| {
        SpeechError::download("Could not download the Whisper model from any source.")
    }))
}

async fn download_from_url(
    client: &reqwest::Client,
    url: &str,
    part_path: &Path,
    progress: &AtomicU64,
    cancel: &CancellationToken,
) -> Result<(), SpeechError> {
    let mut response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(cancelled_download_error()),
        response = client.get(url).send() => response.map_err(|err| {
            SpeechError::download(format!("Whisper model download request failed: {err}"))
        })?,
    };

    let status = response.status();
    if !status.is_success() {
        return Err(SpeechError::download(format!(
            "Whisper model download returned HTTP {status}."
        )));
    }

    let mut file = tokio::fs::File::create(part_path).await.map_err(|err| {
        SpeechError::io(format!(
            "Could not create the Whisper model download file: {err}"
        ))
    })?;
    let mut downloaded: u64 = 0;
    loop {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(cancelled_download_error()),
            chunk = response.chunk() => chunk.map_err(|err| {
                SpeechError::download(format!("Whisper model download stream failed: {err}"))
            })?,
        };
        let Some(bytes) = next else {
            break;
        };
        if bytes.is_empty() {
            continue;
        }
        let new_total = downloaded.saturating_add(bytes.len() as u64);
        if new_total > MODEL_SIZE {
            return Err(SpeechError::download(format!(
                "Whisper model download exceeded the expected size of {MODEL_SIZE} bytes."
            )));
        }
        file.write_all(&bytes).await.map_err(|err| {
            SpeechError::io(format!("Could not write the Whisper model download: {err}"))
        })?;
        downloaded = new_total;
        progress.store(downloaded, Ordering::SeqCst);
    }
    file.flush().await.map_err(|err| {
        SpeechError::io(format!(
            "Could not finish the Whisper model download: {err}"
        ))
    })?;
    drop(file);

    if cancel.is_cancelled() {
        return Err(cancelled_download_error());
    }
    if downloaded != MODEL_SIZE {
        return Err(SpeechError::download(format!(
            "Whisper model download size mismatch: expected {MODEL_SIZE} bytes, received {downloaded}."
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_mismatch_rejects_part_and_keeps_existing_model() {
        let dir = tempfile::tempdir().expect("temp dir");
        let final_path = dir.path().join(MODEL_FILE_NAME);
        let previous = b"previously verified model";
        std::fs::write(&final_path, previous).expect("write previous model");

        let part_path = dir.path().join("bad.part");
        let bad_contents = b"corrupted model bytes";
        std::fs::write(&part_path, bad_contents).expect("write part");

        let wrong_hash = "0".repeat(64);
        let error = commit_part_file(
            &part_path,
            &final_path,
            bad_contents.len() as u64,
            &wrong_hash,
            None,
        )
        .expect_err("checksum mismatch must be rejected");

        assert_eq!(error.code(), "checksum");
        assert!(!part_path.exists(), "the .part file must be removed");
        assert_eq!(
            std::fs::read(&final_path).expect("read previous model"),
            previous,
            "a pre-existing valid model must be untouched"
        );
    }

    #[test]
    fn size_mismatch_rejects_part_and_keeps_existing_model() {
        let dir = tempfile::tempdir().expect("temp dir");
        let final_path = dir.path().join(MODEL_FILE_NAME);
        let previous = b"previously verified model";
        std::fs::write(&final_path, previous).expect("write previous model");

        let part_path = dir.path().join("short.part");
        std::fs::write(&part_path, b"short").expect("write part");

        let error = commit_part_file(&part_path, &final_path, 100, MODEL_SHA256, None)
            .expect_err("size mismatch must be rejected");

        assert_eq!(error.code(), "checksum");
        assert!(!part_path.exists(), "the .part file must be removed");
        assert_eq!(
            std::fs::read(&final_path).expect("read previous model"),
            previous
        );
    }

    #[test]
    fn commit_replaces_final_only_after_verification() {
        let dir = tempfile::tempdir().expect("temp dir");
        let final_path = dir.path().join(MODEL_FILE_NAME);
        std::fs::write(&final_path, b"old model").expect("write old model");

        let part_path = dir.path().join("good.part");
        let contents = b"fresh verified model bytes";
        std::fs::write(&part_path, contents).expect("write part");
        let digest = sha256_file(&part_path, None).expect("hash part");

        commit_part_file(
            &part_path,
            &final_path,
            contents.len() as u64,
            &digest,
            None,
        )
        .expect("commit verified part");

        assert!(!part_path.exists());
        assert_eq!(std::fs::read(&final_path).expect("read model"), contents);
    }
}
