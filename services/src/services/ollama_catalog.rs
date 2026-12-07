//! The catalog of Ollama models suited to Task Proxy's jobs (commit messages, reviews, page drafts): a copy built into
//! the app, and the newest from the CDN, published and signed beside the language packs by the TaskProxyPlugins
//! repository (`models/ollama/catalog.json`). The CDN's is used only when its signature, made with the key app updates
//! are signed with, matches.

use crate::plugins::catalog::{app_public_key, download_limited, verify};
use crate::prelude::*;
use std::sync::LazyLock;

pub(crate) const CATALOG_URL: &str = "https://cdn.myfi.ws/apps/task-proxy/models/ollama/catalog.json";
const CATALOG_MAX_BYTES: usize = 256 * 1024;
const BUILT_IN: &str = include_str!("../../resources/ollama/catalog.json");

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CatalogModel {
    /// What `ollama pull` takes, such as `qwen2.5-coder:7b`.
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub parameters: String,
    /// Its download, in bytes.
    pub size: u64,
    /// The most tokens it reads at once.
    #[serde(default)]
    pub context_length: u64,
    /// Which of Task Proxy's jobs it suits: `commit`, `review`, `pages`.
    #[serde(default)]
    pub jobs: Vec<String>,
    #[serde(default)]
    pub about: String,
}

#[derive(Deserialize)]
struct CatalogFile {
    models: Vec<Value>,
}

/// The models in a catalog's text, leaving out any it can't read or whose name could be taken for something else.
pub(crate) fn parse(text: &str) -> Result<Vec<CatalogModel>, String> {
    let file: CatalogFile = serde_json::from_str(text).map_err(|err| format!("The model catalog could not be read: {err}"))?;
    Ok(file
        .models
        .into_iter()
        .filter_map(|model| serde_json::from_value::<CatalogModel>(model).ok())
        .filter(|model| super::valid_model_name(&model.name).is_ok() && model.size > 0)
        .collect())
}

/// The catalog built into the app.
pub(crate) fn built_in() -> Vec<CatalogModel> {
    parse(BUILT_IN).unwrap_or_default()
}

/// A downloaded catalog, used only when `signature` (minisign's, as base64) is the app key's for it.
pub(crate) fn verified(body: &[u8], signature: &str, public_key: &str) -> Result<Vec<CatalogModel>, String> {
    verify(body, signature.trim(), public_key).map_err(|_| String::from("The model catalog's signature does not match, so the built-in one is used."))?;
    parse(std::str::from_utf8(body).map_err(|_| String::from("The model catalog is not text."))?)
}

/// The CDN's catalog, read once a session.
static FROM_CDN: LazyLock<tokio::sync::Mutex<Option<Vec<CatalogModel>>>> = LazyLock::new(|| tokio::sync::Mutex::new(None));

/// The newest catalog: the CDN's when it can be read and its signature matches, else the built-in one, with why.
pub(crate) async fn catalog(app: &AppCtx) -> (Vec<CatalogModel>, Option<String>) {
    let mut kept = FROM_CDN.lock().await;
    if let Some(models) = kept.as_ref() {
        return (models.clone(), None);
    }
    let read = async {
        let key = app_public_key(app)?;
        let os = crate::os::of(app);
        let body = download_limited(os.as_ref(), CATALOG_URL, CATALOG_MAX_BYTES).await?;
        let signature = download_limited(os.as_ref(), &format!("{CATALOG_URL}.sig"), 4096).await?;
        verified(&body, &String::from_utf8_lossy(&signature), &key)
    };
    match read.await {
        Ok(models) if !models.is_empty() => {
            *kept = Some(models.clone());
            (models, None)
        }
        Ok(_) => (built_in(), None),
        Err(why) => (built_in(), Some(why)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_catalog_reads_with_every_model_named_sized_and_for_a_job() {
        let models = built_in();
        assert!(models.len() >= 10, "{}", models.len());
        let text: Value = serde_json::from_str(BUILT_IN).unwrap();
        assert_eq!(models.len(), text["models"].as_array().unwrap().len(), "none left out");
        for model in &models {
            assert!(model.context_length > 0 && !model.about.is_empty() && !model.title.is_empty(), "{}", model.name);
            assert!(!model.jobs.is_empty() && model.jobs.iter().all(|job| ["commit", "review", "pages"].contains(&job.as_str())), "{}", model.name);
        }
    }

    #[test]
    fn a_model_that_cant_be_read_or_has_a_name_that_isnt_one_is_left_out() {
        let text = r#"{ "models": [
            { "name": "llama3.2:3b", "title": "Llama", "size": 2 },
            { "name": "llama3.2:3b; rm -rf ~", "title": "Bad", "size": 2 },
            { "name": "nothing" },
            { "name": "zero:1b", "title": "Zero", "size": 0 }
        ] }"#;
        assert_eq!(parse(text).unwrap().iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["llama3.2:3b"]);
        assert!(parse("[]").is_err());
    }

    /// A catalog is used only with the app key's signature: one signed with it is checked before it's read, and a
    /// signature that isn't the key's is refused. (The signed file is the test plugin's manifest, with its throwaway
    /// key, which is no catalog, so it's then refused as one.)
    #[test]
    fn a_downloaded_catalog_is_used_only_when_its_signature_matches() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugins");
        let body = fs::read(fixtures.join("test/plugin.json")).unwrap();
        let signature = fs::read_to_string(fixtures.join("test/plugin.json.sig")).unwrap();
        let key = fs::read_to_string(fixtures.join("test-signing.key.pub")).unwrap();
        let signed = verified(&body, &signature, key.trim()).unwrap_err();
        assert!(signed.contains("could not be read"), "the signature matched, so it was read: {signed}");
        let mut changed = body.clone();
        changed.push(b' ');
        assert!(verified(&changed, &signature, key.trim()).unwrap_err().contains("signature does not match"));
    }
}
