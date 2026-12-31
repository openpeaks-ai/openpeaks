use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use super::SpeechError;

pub const MODEL_DISPLAY_NAME: &str = "TinyASR (English, Spanish, Italian, Portuguese)";
const MODEL_BASE_URL: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models";

/// One pinned, gzip-compressed model file.
#[derive(Debug)]
pub struct ModelFile {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// Speech recognizer for English, Spanish, Italian and Portuguese.
pub const RECOGNIZER: ModelFile = ModelFile {
    name: "en-es-it-pt.tzf.gz",
    size: 32_201_841,
    sha256: "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20",
};
/// Spoken language identification, which picks the recognizer's language.
pub const LANGUAGE_ID: ModelFile = ModelFile {
    name: "tinylid.bin.gz",
    size: 3_877_996,
    sha256: "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876",
};
/// Silero voice activity detection.
pub const VOICE_ACTIVITY: ModelFile = ModelFile {
    name: "silero_vad.onnx.gz",
    size: 1_936_861,
    sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
};
const MODEL_FILES: [&ModelFile; 3] = [&RECOGNIZER, &LANGUAGE_ID, &VOICE_ACTIVITY];
pub const MODEL_SIZE: u64 = RECOGNIZER.size + LANGUAGE_ID.size + VOICE_ACTIVITY.size;

const HASH_CHUNK_SIZE: usize = 64 * 1024;

static PART_COUNTER: AtomicU64 = AtomicU64::new(0);

impl ModelFile {
    fn is_present(&self, dir: &Path) -> bool {
        std::fs::metadata(dir.join(self.name))
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() == self.size)
    }

    /// Verify the file's exact size and SHA-256, then decompress it into memory.
    pub fn load(&self, dir: &Path) -> Result<Vec<u8>, SpeechError> {
        let compressed = std::fs::read(dir.join(self.name)).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                SpeechError::model_missing()
            } else {
                SpeechError::io(format!("Could not read the dictation model file: {err}"))
            }
        })?;
        if compressed.len() as u64 != self.size {
            return Err(SpeechError::checksum(format!(
                "Dictation model size mismatch: expected {} bytes, found {}.",
                self.size,
                compressed.len()
            )));
        }
        let digest = format!("{:x}", Sha256::digest(&compressed));
        if digest != self.sha256 {
            return Err(SpeechError::checksum(format!(
                "Dictation model checksum mismatch: expected {}, found {digest}.",
                self.sha256
            )));
        }
        let mut contents = Vec::new();
        GzDecoder::new(compressed.as_slice())
            .read_to_end(&mut contents)
            .map_err(|err| {
                SpeechError::io(format!("Could not decompress the dictation model: {err}"))
            })?;
        Ok(contents)
    }
}

/// App-owned store for the pinned dictation model files.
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

    /// Every model file is present at its expected byte size.
    pub fn is_downloaded(&self) -> bool {
        MODEL_FILES.iter().all(|file| file.is_present(&self.dir))
    }
}

/// Remove the dictation model that releases up to 0.2.0 downloaded. Only that
/// file is deleted; its directory goes too when nothing else is in it.
pub fn remove_legacy_model(app_data_dir: &Path) {
    let dir = app_data_dir.join("whisper");
    match std::fs::remove_file(dir.join("ggml-small.bin")) {
        Ok(()) => {
            let _ = std::fs::remove_dir(dir);
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => eprintln!("Could not remove the old dictation model: {err}"),
    }
}

fn unique_part_path(dir: &Path, name: &str) -> PathBuf {
    let counter = PART_COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{name}.{}.{counter}.part", std::process::id()))
}

fn cancelled_download_error() -> SpeechError {
    SpeechError::download("Dictation model download was cancelled.")
}

/// Hash a file with SHA-256, optionally stopping between chunks when cancelled.
pub fn sha256_file(path: &Path, cancel: Option<&CancellationToken>) -> Result<String, SpeechError> {
    let file = File::open(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            SpeechError::model_missing()
        } else {
            SpeechError::io(format!("Could not open the dictation model file: {err}"))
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
            SpeechError::io(format!("Could not read the dictation model file: {err}"))
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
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
            "Could not finalize the dictation model download: {err}"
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
            "Downloaded dictation model size mismatch: expected {expected_size} bytes, found {}.",
            metadata.len()
        )));
    }
    let digest = sha256_file(part, cancel)?;
    if !digest.eq_ignore_ascii_case(expected_sha256) {
        return Err(SpeechError::checksum(format!(
            "Downloaded dictation model checksum mismatch: expected {expected_sha256}, found {digest}."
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

/// Download every pinned model file that is not installed yet. Each file goes
/// to a unique `.part` file, is verified, and is then committed atomically, so
/// a cancelled or failed download resumes at the first missing file.
pub async fn download_model(
    store: &ModelStore,
    progress: &AtomicU64,
    cancel: &CancellationToken,
) -> Result<(), SpeechError> {
    tokio::fs::create_dir_all(store.dir())
        .await
        .map_err(|err| {
            SpeechError::io(format!(
                "Could not create the dictation model directory: {err}"
            ))
        })?;

    let client = reqwest::Client::builder()
        .user_agent(concat!("OpenPeaks-Coach/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|err| {
            SpeechError::download(format!("Could not initialize the model download: {err}"))
        })?;

    let mut completed = 0;
    for file in MODEL_FILES {
        if !file.is_present(store.dir()) {
            progress.store(completed, Ordering::SeqCst);
            download_file(&client, file, store.dir(), completed, progress, cancel).await?;
        }
        completed += file.size;
    }
    progress.store(completed, Ordering::SeqCst);
    Ok(())
}

async fn download_file(
    client: &reqwest::Client,
    file: &'static ModelFile,
    dir: &Path,
    completed: u64,
    progress: &AtomicU64,
    cancel: &CancellationToken,
) -> Result<(), SpeechError> {
    let part_path = unique_part_path(dir, file.name);
    let mut guard = PartFileGuard::new(part_path.clone());
    let url = format!("{MODEL_BASE_URL}/{}", file.name);
    download_from_url(
        client, &url, &part_path, file.size, completed, progress, cancel,
    )
    .await?;

    let final_path = dir.join(file.name);
    let cancel = cancel.clone();
    tokio::task::spawn_blocking(move || {
        commit_part_file(
            &part_path,
            &final_path,
            file.size,
            file.sha256,
            Some(&cancel),
        )
    })
    .await
    .map_err(|err| {
        SpeechError::download(format!("Could not verify the dictation model: {err}"))
    })??;
    guard.disarm();
    Ok(())
}

async fn download_from_url(
    client: &reqwest::Client,
    url: &str,
    part_path: &Path,
    expected_size: u64,
    completed: u64,
    progress: &AtomicU64,
    cancel: &CancellationToken,
) -> Result<(), SpeechError> {
    let mut response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(cancelled_download_error()),
        response = client.get(url).send() => response.map_err(|err| {
            SpeechError::download(format!("Dictation model download request failed: {err}"))
        })?,
    };

    let status = response.status();
    if !status.is_success() {
        return Err(SpeechError::download(format!(
            "Dictation model download returned HTTP {status}."
        )));
    }

    let mut file = tokio::fs::File::create(part_path).await.map_err(|err| {
        SpeechError::io(format!(
            "Could not create the dictation model download file: {err}"
        ))
    })?;
    let mut downloaded: u64 = 0;
    loop {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(cancelled_download_error()),
            chunk = response.chunk() => chunk.map_err(|err| {
                SpeechError::download(format!("Dictation model download stream failed: {err}"))
            })?,
        };
        let Some(bytes) = next else {
            break;
        };
        if bytes.is_empty() {
            continue;
        }
        let new_total = downloaded.saturating_add(bytes.len() as u64);
        if new_total > expected_size {
            return Err(SpeechError::download(format!(
                "Dictation model download exceeded the expected size of {expected_size} bytes."
            )));
        }
        file.write_all(&bytes).await.map_err(|err| {
            SpeechError::io(format!(
                "Could not write the dictation model download: {err}"
            ))
        })?;
        downloaded = new_total;
        progress.store(completed + downloaded, Ordering::SeqCst);
    }
    file.flush().await.map_err(|err| {
        SpeechError::io(format!(
            "Could not finish the dictation model download: {err}"
        ))
    })?;
    drop(file);

    if cancel.is_cancelled() {
        return Err(cancelled_download_error());
    }
    if downloaded != expected_size {
        return Err(SpeechError::download(format!(
            "Dictation model download size mismatch: expected {expected_size} bytes, received {downloaded}."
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
        let final_path = dir.path().join(RECOGNIZER.name);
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
        let final_path = dir.path().join(RECOGNIZER.name);
        let previous = b"previously verified model";
        std::fs::write(&final_path, previous).expect("write previous model");

        let part_path = dir.path().join("short.part");
        std::fs::write(&part_path, b"short").expect("write part");

        let error = commit_part_file(&part_path, &final_path, 100, RECOGNIZER.sha256, None)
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
        let final_path = dir.path().join(RECOGNIZER.name);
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

    #[test]
    fn model_is_downloaded_only_when_every_file_is_complete() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = ModelStore::new(dir.path().to_path_buf());
        for file in MODEL_FILES {
            assert!(!store.is_downloaded(), "{} is still missing", file.name);
            File::create(dir.path().join(file.name))
                .and_then(|created| created.set_len(file.size))
                .expect("create model file");
        }
        assert!(store.is_downloaded());

        File::create(dir.path().join(LANGUAGE_ID.name))
            .and_then(|truncated| truncated.set_len(LANGUAGE_ID.size - 1))
            .expect("truncate model file");
        assert!(!store.is_downloaded());
    }

    #[test]
    fn corrupted_model_file_is_rejected_on_load() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(
            VOICE_ACTIVITY.load(dir.path()).expect_err("missing").code(),
            "model_missing"
        );
        File::create(dir.path().join(VOICE_ACTIVITY.name))
            .and_then(|created| created.set_len(VOICE_ACTIVITY.size))
            .expect("create model file");
        assert_eq!(
            VOICE_ACTIVITY.load(dir.path()).expect_err("corrupt").code(),
            "checksum"
        );
    }

    #[test]
    fn legacy_cleanup_removes_only_the_old_model() {
        let app_data = tempfile::tempdir().expect("temp dir");
        remove_legacy_model(app_data.path());

        let legacy = app_data.path().join("whisper");
        std::fs::create_dir(&legacy).expect("create legacy dir");
        std::fs::write(legacy.join("ggml-small.bin"), b"old").expect("write model");
        std::fs::write(legacy.join("other.txt"), b"keep").expect("write other file");
        remove_legacy_model(app_data.path());
        assert!(!legacy.join("ggml-small.bin").exists());
        assert!(legacy.join("other.txt").exists());

        std::fs::remove_file(legacy.join("other.txt")).expect("remove other file");
        std::fs::write(legacy.join("ggml-small.bin"), b"old").expect("write model");
        remove_legacy_model(app_data.path());
        assert!(!legacy.exists());
    }
}
