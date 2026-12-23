//! Installed plugins, in the app-local data folder:
//!
//! ```text
//! plugins/plugins.json               which plugins are installed and enabled
//! plugins/<id>/<version>/plugin.json the manifest
//! plugins/<id>/<version>/plugin.wasm the plugin
//! ```
//!
//! Plugins are installed per user and never from a project, so opening a repo cannot install one.
use super::manifest::PluginManifest;
use super::runtime;
use crate::prelude::*;

const REGISTRY_FILE: &str = "plugins.json";
const MANIFEST_FILE: &str = "plugin.json";
const WASM_FILE: &str = "plugin.wasm";
/// The largest plugin Task Proxy installs.
const WASM_MAX_BYTES: usize = 20 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstalledPlugin {
    pub id: String,
    pub version: String,
    pub enabled: bool,
    /// Installed from the catalog with a valid signature, rather than from a folder.
    pub signed: bool,
}

pub(crate) struct Registry {
    pub dir: PathBuf,
}

impl Registry {
    pub fn new(dir: PathBuf) -> Self {
        Registry { dir }
    }

    pub fn list(&self) -> Vec<InstalledPlugin> {
        fs::read_to_string(self.dir.join(REGISTRY_FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// The list to change: as `list`, but a file that is there and can't be read is an error, never an empty list,
    /// which saving would put in its place, forgetting every plugin installed (and that one of them is signed).
    fn list_to_change(&self) -> Result<Vec<InstalledPlugin>, String> {
        let unread = |err: String| format!("The plugin list could not be read, so it was left as it is: {}", err);
        match fs::read_to_string(self.dir.join(REGISTRY_FILE)) {
            Ok(text) => serde_json::from_str(&text).map_err(|err| unread(err.to_string())),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(err) => Err(unread(err.to_string())),
        }
    }

    fn save(&self, list: &[InstalledPlugin]) -> Result<(), String> {
        let json = serde_json::to_string_pretty(list).map_err(|err| err.to_string())?;
        write_atomic(&self.dir.join(REGISTRY_FILE), json.as_bytes())
            .map_err(|err| format!("Could not save the plugin list: {}", err))
    }

    fn version_dir(&self, id: &str, version: &str) -> PathBuf {
        self.dir.join(id).join(version)
    }

    /// Installs a plugin, replacing any other version of it. The plugin must load before it is installed.
    pub fn install(
        &self,
        manifest_json: &str,
        wasm: &[u8],
        signed: bool,
    ) -> Result<PluginManifest, String> {
        let manifest = PluginManifest::parse(manifest_json)?;
        // (A plugin not signed never takes a signed one's place: it would be handed its sign-ins, saved data and the
        // projects set up for it, under hosts of its own choosing)
        let mut list = self.list_to_change()?;
        if !signed && list.iter().any(|installed| installed.id == manifest.id && installed.signed) {
            return Err(format!("A signed plugin with the id {} is installed. Remove it first: its sign-ins and saved data go with it.", manifest.id));
        }
        // (An older one is signed too: offered in place of a newer one, it would bring back what was fixed since)
        if signed && let Some(had) = list.iter().find(|installed| installed.id == manifest.id && installed.signed) {
            crate::services::self_update::not_older(&manifest.name, &manifest.version, &had.version)?;
        }
        if wasm.len() > WASM_MAX_BYTES {
            return Err(String::from("The plugin is larger than 20 MB."));
        }
        runtime::compile(wasm)?;
        let target = self.version_dir(&manifest.id, &manifest.version);
        write_atomic(&target.join(WASM_FILE), wasm).map_err(|err| err.to_string())?;
        write_atomic(&target.join(MANIFEST_FILE), manifest_json.as_bytes())
            .map_err(|err| err.to_string())?;
        let enabled = list
            .iter()
            .find(|installed| installed.id == manifest.id)
            .is_none_or(|installed| installed.enabled);
        list.retain(|installed| installed.id != manifest.id);
        list.push(InstalledPlugin {
            id: manifest.id.clone(),
            version: manifest.version.clone(),
            enabled,
            signed,
        });
        list.sort_by(|a, b| a.id.cmp(&b.id));
        self.save(&list)?;
        self.remove_other_versions(&manifest.id, &manifest.version);
        Ok(manifest)
    }

    /// Installs a plugin from a folder holding plugin.json and plugin.wasm, as a plugin's build writes them; when
    /// `seen` is given, only if its plugin.json is still the one the person was shown.
    pub fn install_folder_seen(&self, folder: &Path, seen: Option<&PluginManifest>) -> Result<PluginManifest, String> {
        let manifest = fs::read_to_string(folder.join(MANIFEST_FILE))
            .map_err(|_| format!("{} has no {}.", folder.display(), MANIFEST_FILE))?;
        if let Some(seen) = seen
            && serde_json::to_value(PluginManifest::parse(&manifest)?).ok() != serde_json::to_value(seen).ok()
        {
            return Err(format!("{} changed since it was looked at. Choose the folder again.", MANIFEST_FILE));
        }
        let wasm = fs::read(folder.join(WASM_FILE))
            .map_err(|_| format!("{} has no {}.", folder.display(), WASM_FILE))?;
        self.install(&manifest, &wasm, false)
    }

    fn remove_other_versions(&self, id: &str, keep: &str) {
        if let Ok(entries) = fs::read_dir(self.dir.join(id)) {
            for entry in entries.flatten() {
                if entry.file_name() != keep {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let mut list = self.list_to_change()?;
        list.retain(|installed| installed.id != id);
        self.save(&list)?;
        if super::manifest::is_slug(id) {
            let _ = fs::remove_dir_all(self.dir.join(id));
        }
        Ok(())
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), String> {
        let mut list = self.list_to_change()?;
        let installed = list
            .iter_mut()
            .find(|installed| installed.id == id)
            .ok_or_else(|| format!("The plugin {} is not installed.", id))?;
        installed.enabled = enabled;
        self.save(&list)
    }

    pub fn manifest(&self, installed: &InstalledPlugin) -> Result<PluginManifest, String> {
        let text = fs::read_to_string(
            self.version_dir(&installed.id, &installed.version)
                .join(MANIFEST_FILE),
        )
        .map_err(|err| {
            format!(
                "The plugin {} is missing its manifest: {}",
                installed.id, err
            )
        })?;
        PluginManifest::parse(&text)
    }

    pub fn wasm(&self, installed: &InstalledPlugin) -> Result<Vec<u8>, String> {
        fs::read(
            self.version_dir(&installed.id, &installed.version)
                .join(WASM_FILE),
        )
        .map_err(|err| format!("The plugin {} is missing its code: {}", installed.id, err))
    }

    /// An enabled plugin, by id.
    pub fn enabled(&self, id: &str) -> Result<InstalledPlugin, String> {
        let installed = self
            .list()
            .into_iter()
            .find(|installed| installed.id == id)
            .ok_or_else(|| format!("The plugin {} is not installed.", id))?;
        if !installed.enabled {
            return Err(format!("The plugin {} is turned off.", id));
        }
        Ok(installed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::runtime::tests::{TEST_MANIFEST, TEST_WASM};

    fn with_version(version: &str) -> String {
        TEST_MANIFEST.replace("\"2.1.0\"", &format!("\"{}\"", version))
    }

    /// A signed plugin is never replaced by an older signed one, only by its own version again or a newer one.
    #[test]
    fn a_signed_plugin_never_goes_back_to_an_older_version() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::new(dir.path().to_path_buf());
        registry.install(&with_version("2.10.0"), TEST_WASM, true).unwrap();
        assert!(registry.install(&with_version("2.9.0"), TEST_WASM, true).unwrap_err().contains("older"));
        assert_eq!(registry.list()[0].version, "2.10.0");
        registry.install(&with_version("2.10.0"), TEST_WASM, true).unwrap();
        registry.remove("test").unwrap();
        registry.install(&with_version("2.9.0"), TEST_WASM, true).unwrap();
    }

    #[test]
    fn installing_replaces_the_old_version_and_keeps_it_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::new(dir.path().to_path_buf());
        assert!(registry.list().is_empty());
        registry
            .install(&with_version("2.1.0"), TEST_WASM, false)
            .unwrap();
        registry.set_enabled("test", false).unwrap();
        registry
            .install(&with_version("2.2.0"), TEST_WASM, true)
            .unwrap();
        assert_eq!(
            registry.list(),
            vec![InstalledPlugin {
                id: "test".into(),
                version: "2.2.0".into(),
                enabled: false,
                signed: true
            }]
        );
        assert!(!dir.path().join("test/2.1.0").exists());
        assert_eq!(registry.wasm(&registry.list()[0]).unwrap(), TEST_WASM);
        assert!(registry.enabled("test").unwrap_err().contains("turned off"));
        registry.set_enabled("test", true).unwrap();
        assert_eq!(
            registry
                .manifest(&registry.enabled("test").unwrap())
                .unwrap()
                .version,
            "2.2.0"
        );
    }

    #[test]
    fn a_plugin_that_does_not_load_or_has_a_bad_manifest_is_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::new(dir.path().to_path_buf());
        assert!(registry.install(TEST_MANIFEST, b"not wasm", false).is_err());
        assert!(registry.install("{}", TEST_WASM, false).is_err());
        assert!(registry.list().is_empty());
        assert!(!dir.path().join("test").exists());
    }

    #[test]
    fn folders_install_and_removing_deletes_the_files() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("build");
        fs::create_dir_all(&source).unwrap();
        let registry = Registry::new(dir.path().join("plugins"));
        assert!(
            registry
                .install_folder_seen(&source, None)
                .unwrap_err()
                .contains("plugin.json")
        );
        fs::write(source.join("plugin.json"), TEST_MANIFEST).unwrap();
        fs::write(source.join("plugin.wasm"), TEST_WASM).unwrap();
        assert_eq!(registry.install_folder_seen(&source, None).unwrap().id, "test");
        assert!(!registry.list()[0].signed);
        registry.remove("test").unwrap();
        assert!(registry.list().is_empty());
        assert!(!dir.path().join("plugins/test").exists());
    }

    /// A plugin list that can't be read is never written over: installing, removing and turning a plugin on or off
    /// refuse, and the file stays as it was (an install once saved a list of only the new plugin over it, and a
    /// folder's plugin passed for no signed one being installed).
    #[test]
    fn a_plugin_list_that_cant_be_read_is_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::new(dir.path().to_path_buf());
        registry.install(TEST_MANIFEST, TEST_WASM, true).unwrap();
        let damaged = "[{ \"id\": \"test\", \"version\": \"2.1.0\", \"enabled\": true, \"signed\": tr";
        fs::write(dir.path().join(REGISTRY_FILE), damaged).unwrap();
        for refused in [
            registry.install(&with_version("2.2.0"), TEST_WASM, false).map(|_| ()),
            registry.remove("test"),
            registry.set_enabled("test", false),
        ] {
            assert!(refused.unwrap_err().contains("could not be read"));
        }
        assert_eq!(fs::read_to_string(dir.path().join(REGISTRY_FILE)).unwrap(), damaged);
        assert!(dir.path().join("test/2.1.0/plugin.wasm").exists(), "its files stay");
        assert!(!dir.path().join("test/2.2.0").exists(), "nothing of the refused one was written");
    }

    /// A folder's plugin never replaces a signed one of the same id, and installs only the plugin.json looked at.
    #[test]
    fn a_folder_never_takes_a_signed_plugins_place() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("build");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("plugin.json"), TEST_MANIFEST).unwrap();
        fs::write(source.join("plugin.wasm"), TEST_WASM).unwrap();
        let registry = Registry::new(dir.path().join("plugins"));
        registry.install(TEST_MANIFEST, TEST_WASM, true).unwrap();
        assert!(registry.install_folder_seen(&source, None).unwrap_err().contains("Remove it first"));
        assert!(registry.list()[0].signed, "the signed one stays");
        registry.remove("test").unwrap();
        let seen = PluginManifest::parse(TEST_MANIFEST).unwrap();
        // (Another host to reach, as a swapped plugin.json would ask)
        let changed = TEST_MANIFEST.replacen("\"*.example.com\"", "\"*.example.com\", \"evil.example.net\"", 1);
        fs::write(source.join("plugin.json"), &changed).unwrap();
        assert_ne!(serde_json::to_value(PluginManifest::parse(&changed).unwrap()).unwrap(), serde_json::to_value(&seen).unwrap(), "{changed}");
        assert!(registry.install_folder_seen(&source, Some(&seen)).unwrap_err().contains("changed since"));
        fs::write(source.join("plugin.json"), TEST_MANIFEST).unwrap();
        assert_eq!(registry.install_folder_seen(&source, Some(&seen)).unwrap().id, "test");
    }
}
