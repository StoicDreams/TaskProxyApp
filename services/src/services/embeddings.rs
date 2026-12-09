//! Text embeddings for finding things by meaning: one embedder for the app, loaded the first time it's asked for,
//! off the window's thread, and shared by agents' memory and emoji search, so the model is in memory once. The real one
//! is fastembed's AllMiniLML6V2, kept in the data folder's `fastembed/`. A test's computer never loads it (no network
//! to download from), and whoever asks falls back to matching words; a load that failed is tried again after a while.

use crate::app::AppCtx;
use base64::Engine;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long after a failed load before asking loads again.
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// The real embedder's model, named in what's kept with each vector.
pub const MODEL_ID: &str = "fastembed/AllMiniLML6V2";

/// Turns texts into vectors, one per text, in their order.
pub trait Embedder: Send + Sync {
    /// The model the vectors come from: vectors from different ones can't be compared.
    fn model_id(&self) -> &str;
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String>;
}

#[derive(Default)]
struct Loaded {
    embedder: Option<Arc<dyn Embedder>>,
    loading: bool,
    error: Option<String>,
    last_attempt: Option<Instant>,
}

/// The app's embedder, once loaded, whether it's loading, and why it last failed.
#[derive(Default)]
pub struct EmbeddingsState(Mutex<Loaded>);

/// The embedder when it's ready; otherwise starts loading it (unless loading, or it failed a moment ago) and says
/// why there's none yet.
pub fn ready(app: &AppCtx) -> Result<Arc<dyn Embedder>, String> {
    let state = app.state::<EmbeddingsState>();
    let mut loaded = state.0.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(embedder) = &loaded.embedder {
        return Ok(embedder.clone());
    }
    if loaded.loading {
        return Err(String::from("The model is still loading (downloaded once, about 90 MB)."));
    }
    if loaded.last_attempt.is_some_and(|at| at.elapsed() < RETRY_AFTER) {
        return Err(loaded.error.clone().unwrap_or_else(|| String::from("The model isn't loaded.")));
    }
    loaded.last_attempt = Some(Instant::now());
    // The model is downloaded from Hugging Face the first time, which a test's computer can't reach.
    let cache_dir = if crate::os::played_by_default() {
        Err(String::from("A test's computer has no network to download the model from."))
    } else {
        app.data_dir().map(|dir| dir.join("fastembed"))
    };
    let cache_dir = match cache_dir {
        Ok(dir) => dir,
        Err(err) => {
            loaded.error = Some(err.clone());
            return Err(err);
        }
    };
    loaded.loading = true;
    drop(loaded);
    let app = app.clone();
    crate::app::spawn_blocking(move || {
        let built = FastEmbedder::load(cache_dir);
        let mut loaded = app.state::<EmbeddingsState>().0.lock().unwrap_or_else(|e| e.into_inner());
        loaded.loading = false;
        match built {
            Ok(embedder) => {
                loaded.embedder = Some(Arc::new(embedder));
                loaded.error = None;
            }
            Err(err) => {
                eprintln!("Searches by meaning are matching words only. {err}");
                loaded.error = Some(err);
            }
        }
    });
    Err(String::from("The model is loading (downloaded once, about 90 MB)."))
}

/// fastembed's AllMiniLML6V2.
struct FastEmbedder(Mutex<fastembed::TextEmbedding>);

impl FastEmbedder {
    fn load(cache_dir: std::path::PathBuf) -> Result<FastEmbedder, String> {
        let model = fastembed::TextEmbedding::try_new(
            fastembed::TextInitOptions::new(fastembed::EmbeddingModel::AllMiniLML6V2).with_cache_dir(cache_dir).with_show_download_progress(false),
        )
        .map_err(|e| format!("The model couldn't load: {e}"))?;
        Ok(FastEmbedder(Mutex::new(model)))
    }
}

impl Embedder for FastEmbedder {
    fn model_id(&self) -> &str {
        MODEL_ID
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).embed(texts, None).map_err(|e| format!("Embedding failed: {e}"))
    }
}

/// How alike two vectors point, from -1 to 1 (0 for vectors of different lengths or none).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut aa, mut bb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        aa += x * x;
        bb += y * y;
    }
    if aa == 0.0 || bb == 0.0 { 0.0 } else { dot / (aa.sqrt() * bb.sqrt()) }
}

/// A vector kept compactly: base64 of its little-endian f32s.
pub fn encode(vector: &[f32]) -> String {
    let bytes: Vec<u8> = vector.iter().flat_map(|v| v.to_le_bytes()).collect();
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(bytes)
}

/// A vector `encode` kept, or none for anything else.
pub fn decode(text: &str) -> Option<Vec<f32>> {
    let bytes = base64::engine::general_purpose::STANDARD_NO_PAD.decode(text).ok()?;
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }
    Some(bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect())
}

#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;

    /// Gives the app `embedder`, ready at once.
    pub fn set(app: &AppCtx, embedder: Arc<dyn Embedder>) {
        let mut loaded = app.state::<EmbeddingsState>().0.lock().unwrap_or_else(|e| e.into_inner());
        loaded.embedder = Some(embedder);
        loaded.loading = false;
        loaded.error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vectors_keep_through_their_text() {
        let vector = vec![0.5, -1.25, 3.0e-7, 0.0];
        assert_eq!(decode(&encode(&vector)), Some(vector));
        assert_eq!(decode("not base64!"), None);
        assert_eq!(decode(""), None);
        assert!((cosine(&[1.0, 0.0], &[2.0, 0.0]) - 1.0).abs() < 1e-6);
        assert_eq!(cosine(&[1.0, 0.0], &[0.0, 1.0]), 0.0);
        assert_eq!(cosine(&[1.0], &[1.0, 0.0]), 0.0);
    }

    #[test]
    fn a_tests_computer_never_loads_the_model_and_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let why = ready(&app).err().unwrap();
        assert!(why.contains("no network"), "{why}");
        assert!(ready(&app).err().unwrap().contains("no network"), "not tried again at once");
        assert!(!dir.path().join("fastembed").exists(), "nothing was downloaded");
    }
}
