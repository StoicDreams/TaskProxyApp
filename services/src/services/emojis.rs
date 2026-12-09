use crate::prelude::*;
use crate::services::embeddings::{self, Embedder};

/// How many results a search returns.
const MAX_RESULTS: usize = 30;

/// An emoji that can be searched for.
pub(crate) struct EmojiEntry {
    /// The shortcode, such as `grinning_face`.
    pub key: String,
    /// The shortcode with spaces, shown to the user.
    pub name: String,
    /// The text that is matched against a search, lowercase.
    pub description: String,
}

/// The embedding of each entry's description, in the same order, from one model.
pub(crate) struct EmojiIndex {
    pub model_id: String,
    pub embeddings: Vec<Vec<f32>>,
}

#[derive(Default)]
pub(crate) struct EmojiState {
    /// Every supported emoji, available as soon as the list arrives, so searches work before the model loads.
    pub entries: Vec<EmojiEntry>,
    /// The entries' embeddings, made once the app's embedder (`embeddings::ready`) is ready, and again when its model
    /// changes.
    pub index: Option<EmojiIndex>,
}

pub(crate) type SharedEmojiState = Arc<Mutex<EmojiState>>;

/// Describe each supported emoji by its name and shortcode.
fn emoji_entries(supported_emojis: &[String]) -> Vec<EmojiEntry> {
    supported_emojis
        .iter()
        .map(|key| {
            let name = key.replace('_', " ");
            let description = match ::emojis::get_by_shortcode(key) {
                Some(e) => format!("{} {}", e.name(), e.shortcode().unwrap_or("")),
                None => name.clone(),
            };
            EmojiEntry {
                key: key.clone(),
                name,
                description: description.replace('_', " ").to_lowercase(),
            }
        })
        .collect()
}

/// Match a search against the emoji names when the model is not available.
/// Words that start a word in the name count more than words found inside one.
fn keyword_search(entries: &[EmojiEntry], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let terms: Vec<&str> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, usize)> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let words: Vec<&str> = entry
                .description
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .collect();
            let score: usize = terms
                .iter()
                .map(|term| {
                    if words.contains(term) {
                        3
                    } else if words.iter().any(|word| word.starts_with(term)) {
                        2
                    } else if entry.description.contains(term) {
                        1
                    } else {
                        0
                    }
                })
                .sum();
            (score > 0).then_some((index, score))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| entries[a.0].name.len().cmp(&entries[b.0].name.len()))
    });
    scored
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(index, _)| index)
        .collect()
}

/// Embeds every entry's description with `embedder` unless that model's are already kept.
fn index_with(state: &mut EmojiState, embedder: &dyn Embedder) -> Result<(), String> {
    if state.entries.is_empty() || state.index.as_ref().is_some_and(|index| index.model_id == embedder.model_id() && index.embeddings.len() == state.entries.len()) {
        return Ok(());
    }
    state.index = None;
    let descriptions: Vec<String> = state.entries.iter().map(|entry| entry.description.clone()).collect();
    let embeddings = embedder.embed(&descriptions).map_err(|e| format!("Failed to embed emojis: {e}"))?;
    if embeddings.len() != descriptions.len() {
        return Err(String::from("Failed to embed emojis: the model returned too few embeddings."));
    }
    state.index = Some(EmojiIndex { model_id: embedder.model_id().to_string(), embeddings });
    Ok(())
}

/// Find the emojis closest to a search, by meaning when the app's embedder is ready (indexing the descriptions
/// first if they aren't yet), and by name otherwise.
fn search(state: &mut EmojiState, embedder: Option<&dyn Embedder>, query: &str) -> Result<Vec<usize>, String> {
    let Some(embedder) = embedder else {
        return Ok(keyword_search(&state.entries, query));
    };
    if let Err(err) = index_with(state, embedder) {
        eprintln!("Emoji search is matching names only. {err}");
        return Ok(keyword_search(&state.entries, query));
    }
    let Some(index) = state.index.as_ref() else {
        return Ok(Vec::new());
    };
    let query_embedding = embedder
        .embed(&[query.to_string()])
        .map_err(|e| format!("Failed to embed query: {e}"))?
        .pop()
        .ok_or("Model returned no embedding.")?;
    let mut scored: Vec<(usize, f32)> = index
        .embeddings
        .iter()
        .enumerate()
        .map(|(at, emb)| (at, embeddings::cosine(&query_embedding, emb)))
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    Ok(scored.into_iter().take(MAX_RESULTS).map(|(at, _)| at).collect())
}

/// Keeps the emojis to search and indexes them if the app's embedder is ready; otherwise it starts loading (or is
/// tried again after a failure) and searches match names until it's ready.
pub(crate) async fn init_emoji_search(
    app_handle: AppCtx,
    supported_emojis: Vec<String>,
    state: &SharedEmojiState,
) -> Result<String, String> {
    {
        let mut emoji_state = state.lock().map_err(|_| "Failed to lock emoji state")?;
        let entries = emoji_entries(&supported_emojis);
        let same = entries.len() == emoji_state.entries.len() && entries.iter().zip(&emoji_state.entries).all(|(a, b)| a.key == b.key);
        if !same {
            emoji_state.entries = entries;
            emoji_state.index = None;
        }
    }
    let embedder = embeddings::ready(&app_handle).map_err(|why| format!("Emoji search will match names only. {why}"))?;
    let state = state.clone();
    task::spawn_blocking(move || {
        let mut emoji_state = state.lock().map_err(|_| "Failed to lock emoji state")?;
        index_with(&mut emoji_state, embedder.as_ref())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok("Initialized".to_string())
}

pub(crate) async fn search_emojis(
    app_handle: AppCtx,
    query: String,
    state: &SharedEmojiState,
) -> Result<Vec<serde_json::Value>, String> {
    // Asking for the embedder starts its load, or tries a failed one again after a while.
    let embedder = embeddings::ready(&app_handle).ok();
    let state = state.clone();
    task::spawn_blocking(move || -> Result<_, String> {
        let mut emoji_state = state.lock().map_err(|_| "Failed to lock emoji state")?;
        let indexes = search(&mut emoji_state, embedder.as_deref(), &query)?;
        Ok(indexes
            .into_iter()
            .map(|at| {
                let entry = &emoji_state.entries[at];
                serde_json::json!({ "emoji": entry.key, "name": entry.name })
            })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(keys: &[&str]) -> Vec<EmojiEntry> {
        emoji_entries(&keys.iter().map(|key| key.to_string()).collect::<Vec<_>>())
    }

    fn found(entries: &[EmojiEntry], query: &str) -> Vec<String> {
        keyword_search(entries, query)
            .into_iter()
            .map(|index| entries[index].key.clone())
            .collect()
    }

    #[test]
    fn keyword_search_matches_names_without_the_model() {
        let list = entries(&["grinning", "heart", "broken_heart", "red_car", "smile"]);
        assert_eq!(found(&list, "heart"), vec!["heart", "broken_heart"]);
        assert_eq!(found(&list, "Broken Heart"), vec!["broken_heart", "heart"]);
        assert_eq!(found(&list, "car"), vec!["red_car"]);
    }

    #[test]
    fn keyword_search_prefers_whole_words_then_word_starts() {
        let list = entries(&["scarf", "carpentry_saw", "car"]);
        assert_eq!(found(&list, "car"), vec!["car", "carpentry_saw", "scarf"]);
    }

    #[tokio::test]
    async fn a_tests_computer_never_downloads_the_model_and_searches_names() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let state: SharedEmojiState = Default::default();
        let keys = vec![String::from("heart"), String::from("broken_heart")];
        let error = init_emoji_search(app.clone(), keys, &state).await.unwrap_err();
        assert!(error.contains("no network"), "{error}");
        assert!(!dir.path().join("fastembed").exists(), "nothing was downloaded");
        let found = search_emojis(app, String::from("heart"), &state).await.unwrap();
        assert_eq!(found[0]["emoji"], "heart");
    }

    #[test]
    fn keyword_search_with_nothing_to_match_finds_nothing() {
        let list = entries(&["heart", "smile"]);
        assert!(found(&list, "  ").is_empty());
        assert!(found(&list, "zebra").is_empty());
        assert!(found(&[], "heart").is_empty());
    }

    #[test]
    fn search_without_a_model_falls_back_to_names() {
        let mut state = EmojiState { entries: entries(&["heart", "smile"]), ..Default::default() };
        let indexes = search(&mut state, None, "smile").expect("search works without the model");
        assert_eq!(indexes, vec![1]);
    }

    /// A tiny embedder: words of a concept share its dimension, other words get one of their own by hash.
    struct Concepts {
        model: String,
        asked: Mutex<Vec<Vec<String>>>,
    }

    const CONCEPTS: &[&[&str]] = &[&["love", "heart", "hearts"], &["happy", "smile", "grinning"], &["car", "drive"]];

    impl Concepts {
        fn new(model: &str) -> Arc<Concepts> {
            Arc::new(Concepts { model: String::from(model), asked: Mutex::default() })
        }

        /// How many times it was asked to embed more than one text (the descriptions).
        fn batches(&self) -> usize {
            self.asked.lock().unwrap().iter().filter(|texts| texts.len() > 1).count()
        }
    }

    impl Embedder for Concepts {
        fn model_id(&self) -> &str {
            &self.model
        }
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            self.asked.lock().unwrap().push(texts.to_vec());
            Ok(texts
                .iter()
                .map(|text| {
                    let mut v = vec![0.0f32; CONCEPTS.len() + 64];
                    for word in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase) {
                        let at = CONCEPTS.iter().position(|c| c.contains(&word.as_str())).unwrap_or_else(|| {
                            CONCEPTS.len() + word.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize)) % 64
                        });
                        v[at] += 1.0;
                    }
                    v
                })
                .collect())
        }
    }

    #[tokio::test]
    async fn search_ranks_by_meaning_through_the_apps_embedder_indexing_once_per_model() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let concepts = Concepts::new("concepts");
        embeddings::testing::set(&app, concepts.clone());
        let state: SharedEmojiState = Default::default();
        let keys: Vec<String> = ["red_car", "smile", "heart"].iter().map(|k| k.to_string()).collect();
        assert_eq!(keyword_search(&emoji_entries(&keys), "love").len(), 0, "no name holds the word");
        assert_eq!(init_emoji_search(app.clone(), keys.clone(), &state).await.unwrap(), "Initialized");
        let found = search_emojis(app.clone(), String::from("love"), &state).await.unwrap();
        assert_eq!(found[0]["emoji"], "heart");
        let found = search_emojis(app.clone(), String::from("happy"), &state).await.unwrap();
        assert_eq!(found[0]["emoji"], "smile");
        init_emoji_search(app.clone(), keys, &state).await.unwrap();
        assert_eq!(concepts.batches(), 1, "the descriptions were embedded once");

        let other = Concepts::new("other");
        embeddings::testing::set(&app, other.clone());
        let found = search_emojis(app, String::from("drive"), &state).await.unwrap();
        assert_eq!(found[0]["emoji"], "red_car");
        assert_eq!(other.batches(), 1, "a new model indexes the descriptions again");
        assert_eq!(concepts.batches(), 1);
    }

    #[test]
    fn keyword_search_returns_at_most_the_result_limit() {
        let keys: Vec<String> = (0..50).map(|i| format!("heart_{i}")).collect();
        let list = emoji_entries(&keys);
        assert_eq!(keyword_search(&list, "heart").len(), MAX_RESULTS);
    }
}
