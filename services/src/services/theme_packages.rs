//! Theme packages: themes for the Theme tool, beyond Task Proxy's own, installed from the Plugins tool's Themes tab.
//!
//! A package is data, not code: new categories, and themes each in one of them or in one of Task Proxy's own, every
//! theme its seven colours and its look by Fabric UI's names. Packages are listed in a catalog beside the plugin and
//! language catalogs, signed with the same key as app updates, and checked before they are saved, so a changed
//! package on the CDN is never used. The native screens make each theme and offer only those that read well
//! (`native/src/look.rs`).
//!
//! Installed packages are kept as their signed JSON in `themes/` in the app-local data folder. A theme is saved as
//! chosen by its package's id and its own (`arcade.vector`).
use crate::plugins::catalog::{app_public_key, verify};
use crate::plugins::manifest::is_slug;
use crate::prelude::*;
use std::sync::LazyLock;
use std::sync::atomic::AtomicU64;

pub(crate) const CATALOG_URL: &str = "https://cdn.myfi.ws/apps/task-proxy/themes/catalog.json";
/// Packages may only come from here.
const CATALOG_ROOT: &str = "https://cdn.myfi.ws/apps/task-proxy/themes/";
const PACKAGE_MAX_BYTES: usize = 512 * 1024;

/// Task Proxy's own categories, by id, which a package adds to without declaring them.
pub const BUILT_IN_CATEGORIES: [&str; 8] = ["classic", "colors", "organic", "electric", "earth", "sky", "space", "ocean"];

/// Whose work a package's themes are based on, and under what licence.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Credit {
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub url: String,
}

/// A category a package adds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PackageCategory {
    pub id: String,
    pub name: String,
}

/// A theme's seven colours, as `#rrggbb`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ThemeColors {
    pub background: String,
    pub title: String,
    pub primary: String,
    pub secondary: String,
    pub tertiary: String,
    pub active: String,
    pub button: String,
}

impl ThemeColors {
    /// The seven in Fabric UI's order (background, title, primary, secondary, tertiary, active, button), each
    /// `0xrrggbb`, or None when one isn't `#rrggbb`.
    pub fn as_hex(&self) -> Option<[u32; 7]> {
        let parse = |text: &str| {
            let hex = text.trim().strip_prefix('#')?;
            (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| u32::from_str_radix(hex, 16).ok()).flatten()
        };
        Some([
            parse(&self.background)?,
            parse(&self.title)?,
            parse(&self.primary)?,
            parse(&self.secondary)?,
            parse(&self.tertiary)?,
            parse(&self.active)?,
            parse(&self.button)?,
        ])
    }
}

/// How a theme draws beyond its colours, by Fabric UI's names: each left out is the plain one.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ThemeLook {
    #[serde(default)]
    pub heading_font: Option<String>,
    #[serde(default)]
    pub heading_caps: bool,
    #[serde(default)]
    pub heading_style: Option<String>,
    #[serde(default)]
    pub mark: Option<String>,
    #[serde(default)]
    pub texture: Option<String>,
    #[serde(default)]
    pub segment: Option<String>,
    #[serde(default)]
    pub glows: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PackageTheme {
    pub id: String,
    pub name: String,
    pub category: String,
    pub dark: bool,
    pub colors: ThemeColors,
    #[serde(default)]
    pub look: ThemeLook,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ThemePackage {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub credits: Vec<Credit>,
    #[serde(default)]
    pub categories: Vec<PackageCategory>,
    pub themes: Vec<PackageTheme>,
}

impl ThemePackage {
    pub fn parse(text: &str) -> Result<ThemePackage, String> {
        let package: ThemePackage = serde_json::from_str(text).map_err(|err| format!("The theme package could not be read: {err}"))?;
        package.check()?;
        Ok(package)
    }

    /// What Task Proxy needs of a package before using it: ids it can save by, categories that are there, and colours
    /// it can read. Whether each theme reads well is the native screens' to check, as they make it.
    fn check(&self) -> Result<(), String> {
        if !is_slug(&self.id) {
            return Err(format!("{} is not a theme package id.", self.id));
        }
        let parts: Vec<&str> = self.version.split('.').collect();
        if parts.len() != 3 || parts.iter().any(|part| part.is_empty() || !part.chars().all(|c| c.is_ascii_digit())) {
            return Err(format!("{} has a version that isn't like 1.2.3: {}", self.name, self.version));
        }
        if self.themes.is_empty() {
            return Err(format!("{} has no themes.", self.name));
        }
        let mut categories = std::collections::HashSet::new();
        for category in &self.categories {
            if !is_slug(&category.id) || category.name.trim().is_empty() {
                return Err(format!("{} has a category without an id or name it can use: {}", self.name, category.id));
            }
            if BUILT_IN_CATEGORIES.contains(&category.id.as_str()) {
                return Err(format!("{} declares {}, which is Task Proxy's own category.", self.name, category.id));
            }
            if !categories.insert(category.id.as_str()) {
                return Err(format!("{} declares {} twice.", self.name, category.id));
            }
        }
        let mut ids = std::collections::HashSet::new();
        for theme in &self.themes {
            if !is_slug(&theme.id) || theme.name.trim().is_empty() {
                return Err(format!("{} has a theme without an id or name it can use: {}", self.name, theme.id));
            }
            if !ids.insert(theme.id.as_str()) {
                return Err(format!("{} has two themes with the id {}.", self.name, theme.id));
            }
            if !BUILT_IN_CATEGORIES.contains(&theme.category.as_str()) && !categories.contains(theme.category.as_str()) {
                return Err(format!("{}'s {} is in {}, a category that isn't there.", self.name, theme.name, theme.category));
            }
            if theme.colors.as_hex().is_none() {
                return Err(format!("{}'s {} has a colour that isn't #rrggbb.", self.name, theme.name));
            }
        }
        Ok(())
    }
}

/// The id a theme of a package is saved by when chosen.
pub fn saved_id(package: &str, theme: &str) -> String {
    format!("{package}.{theme}")
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThemeCatalogEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub credits: Vec<Credit>,
    #[serde(default)]
    pub categories: Vec<PackageCategory>,
    /// The themes, to show before installing.
    #[serde(default)]
    pub themes: Vec<PackageTheme>,
    /// Where the package is, and its signature (minisign's, as base64).
    pub package: String,
    pub package_signature: String,
}

/// Checks a downloaded package against its catalog entry and signature.
pub(crate) fn verify_package(entry: &ThemeCatalogEntry, body: &[u8], public_key: &str) -> Result<ThemePackage, String> {
    verify(body, &entry.package_signature, public_key)
        .map_err(|_| String::from("The signature does not match, so the theme package was not installed."))?;
    let text = std::str::from_utf8(body).map_err(|_| String::from("The theme package is not text."))?;
    let package = ThemePackage::parse(text)?;
    if package.id != entry.id || package.version != entry.version {
        return Err(format!("The catalog lists {} {}, but the download is {} {}.", entry.id, entry.version, package.id, package.version));
    }
    Ok(package)
}

/* ---- Installed packages ---- */

/// The installed packages, read once and again after each install or removal.
static INSTALLED: LazyLock<Mutex<Option<Vec<ThemePackage>>>> = LazyLock::new(|| Mutex::new(None));
static FOLDER: LazyLock<Mutex<Option<PathBuf>>> = LazyLock::new(|| Mutex::new(None));
/// Counts installs and removals, so the native screens make their themes again when the packages change.
static CHANGES: AtomicU64 = AtomicU64::new(0);

fn folder(app: &AppCtx) -> Result<PathBuf, String> {
    let folder = app.data_dir().map_err(|err| format!("Themes: {err}"))?.join("themes");
    if let Ok(mut known) = FOLDER.lock() {
        *known = Some(folder.clone());
    }
    Ok(folder)
}

fn read_installed(folder: &Path) -> Vec<ThemePackage> {
    let mut packages: Vec<ThemePackage> = fs::read_dir(folder)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
                .filter_map(|entry| fs::read_to_string(entry.path()).ok())
                .filter_map(|text| ThemePackage::parse(&text).ok())
                .collect()
        })
        .unwrap_or_default();
    packages.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    packages
}

/// The packages installed on this computer, by name.
pub fn installed() -> Vec<ThemePackage> {
    let mut cache = match INSTALLED.lock() {
        Ok(cache) => cache,
        Err(_) => return Vec::new(),
    };
    if cache.is_none() {
        let folder = FOLDER.lock().ok().and_then(|folder| folder.clone());
        *cache = Some(folder.map(|folder| read_installed(&folder)).unwrap_or_default());
    }
    cache.clone().unwrap_or_default()
}

/// How many times the installed packages have changed since Task Proxy started: the same number, the same packages.
pub fn changes() -> u64 {
    CHANGES.load(Ordering::SeqCst)
}

fn forget_installed() {
    if let Ok(mut cache) = INSTALLED.lock() {
        *cache = None;
    }
    CHANGES.fetch_add(1, Ordering::SeqCst);
}

/// Finds the installed packages' folder, as the app starts.
pub(crate) fn init(app: &AppCtx) {
    let _ = folder(app);
    forget_installed();
}

/* ---- Downloads ---- */

async fn download(os: &dyn crate::os::Os, url: &str) -> Result<Vec<u8>, String> {
    if !url.starts_with(CATALOG_ROOT) {
        return Err(format!("The catalog points outside the theme catalog: {url}"));
    }
    crate::plugins::catalog::download_limited(os, url, PACKAGE_MAX_BYTES).await
}

pub(crate) fn read_catalog(body: &[u8]) -> Result<Vec<ThemeCatalogEntry>, String> {
    let entries: Vec<Value> = serde_json::from_slice(body).map_err(|err| format!("The theme catalog could not be read: {err}"))?;
    Ok(entries.into_iter().filter_map(|entry| serde_json::from_value(entry).ok()).collect())
}

/* ---- Commands ---- */

pub(crate) async fn theme_installed(app_handle: AppCtx) -> Result<Vec<ThemePackage>, String> {
    folder(&app_handle)?;
    task::spawn_blocking(installed).await.map_err(|err| err.to_string())
}

pub(crate) async fn theme_catalog(app_handle: AppCtx) -> Result<Vec<ThemeCatalogEntry>, String> {
    read_catalog(&download(crate::os::of(&app_handle).as_ref(), CATALOG_URL).await?)
}

/// Installs, or updates, a package from the catalog, after checking its signature.
pub(crate) async fn theme_install(app_handle: AppCtx, id: String) -> Result<ThemePackage, String> {
    let os = crate::os::of(&app_handle);
    let catalog = read_catalog(&download(os.as_ref(), CATALOG_URL).await?)?;
    let entry = catalog.into_iter().find(|entry| entry.id == id).ok_or_else(|| format!("{id} is not in the theme catalog."))?;
    let body = download(os.as_ref(), &entry.package).await?;
    let package = verify_package(&entry, &body, &app_public_key(&app_handle)?)?;
    if let Some(had) = installed().iter().find(|had| had.id == package.id) {
        super::self_update::not_older(&package.name, &package.version, &had.version)?;
    }
    save(&folder(&app_handle)?, &package.id, &body)?;
    Ok(package)
}

fn save(folder: &Path, id: &str, body: &[u8]) -> Result<(), String> {
    fs::create_dir_all(folder).map_err(|err| format!("Themes: {err}"))?;
    write_atomic(&folder.join(format!("{id}.json")), body).map_err(|err| format!("Themes: {err}"))?;
    forget_installed();
    Ok(())
}

pub(crate) async fn theme_remove(app_handle: AppCtx, id: String) -> Result<(), String> {
    if !is_slug(&id) {
        return Err(format!("{id} is not a theme package id."));
    }
    remove(&folder(&app_handle)?, &id)
}

fn remove(folder: &Path, id: &str) -> Result<(), String> {
    let file = folder.join(format!("{id}.json"));
    if file.exists() {
        fs::remove_file(&file).map_err(|err| format!("Themes: {err}"))?;
    }
    forget_installed();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package() -> Value {
        serde_json::json!({
            "id": "arcade", "name": "Arcade", "version": "1.0.0", "description": "Arcade themes.",
            "credits": [{ "name": "Sample", "author": "Someone", "license": "MIT", "url": "https://example.com" }],
            "categories": [{ "id": "arcade", "name": "Arcade" }],
            "themes": [
                { "id": "vector", "name": "Vector", "category": "arcade", "dark": true,
                  "colors": { "background": "#05070d", "title": "#0b1a2a", "primary": "#39ff88", "secondary": "#1c2c3c", "tertiary": "#ff3df2", "active": "#39d0ff", "button": "#1f8f5a" },
                  "look": { "headingFont": "tech", "headingCaps": true, "segment": "neon", "glows": "both" } },
                { "id": "starfighter", "name": "Starfighter", "category": "space", "dark": true,
                  "colors": { "background": "#0a0c14", "title": "#141a2c", "primary": "#ff8a3d", "secondary": "#22283a", "tertiary": "#5ad1ff", "active": "#ffd23d", "button": "#3b5bd6" } },
            ],
        })
    }

    #[test]
    fn a_package_is_read_with_its_categories_themes_and_looks() {
        let read = ThemePackage::parse(&package().to_string()).unwrap();
        assert_eq!(read.categories[0].name, "Arcade");
        assert_eq!(read.themes.len(), 2);
        assert_eq!(read.themes[0].colors.as_hex().unwrap()[0], 0x05070d);
        assert_eq!(read.themes[0].look.segment.as_deref(), Some("neon"));
        assert!(read.themes[0].look.heading_caps);
        // A theme without a look draws plainly
        assert_eq!(read.themes[1].look, ThemeLook::default());
        assert_eq!(read.credits[0].license, "MIT");
        assert_eq!(saved_id(&read.id, &read.themes[0].id), "arcade.vector");
    }

    /// A package is refused when Task Proxy couldn't save its themes by their ids, find their categories, or read
    /// their colours.
    #[test]
    fn a_package_it_cant_use_is_refused() {
        let refused = |change: &dyn Fn(&mut Value)| {
            let mut value = package();
            change(&mut value);
            ThemePackage::parse(&value.to_string()).is_err()
        };
        assert!(!refused(&|_| {}));
        assert!(refused(&|v| v["id"] = Value::from("../arcade")));
        assert!(refused(&|v| v["version"] = Value::from("one")));
        assert!(refused(&|v| v["themes"] = serde_json::json!([])));
        assert!(refused(&|v| v["themes"][0]["id"] = Value::from("8-bit")));
        assert!(refused(&|v| v["themes"][1]["id"] = Value::from("vector")), "two themes with one id");
        assert!(refused(&|v| v["themes"][0]["category"] = Value::from("retro")), "a category that isn't there");
        assert!(refused(&|v| v["categories"][0]["id"] = Value::from("space")), "Task Proxy's own category declared");
        assert!(refused(&|v| v["categories"][0]["name"] = Value::from(" ")));
        assert!(refused(&|v| v["themes"][0]["colors"]["primary"] = Value::from("green")));
        assert!(refused(&|v| v["themes"][0]["colors"]["primary"] = Value::from("#39ff8")));
        assert!(refused(&|v| { v["themes"][0]["colors"].as_object_mut().unwrap().remove("button"); }));
    }

    #[test]
    fn a_package_is_only_used_when_its_signature_and_catalog_entry_match() {
        let entry = ThemeCatalogEntry {
            id: String::from("arcade"),
            name: String::from("Arcade"),
            version: String::from("1.0.0"),
            description: String::new(),
            credits: Vec::new(),
            categories: Vec::new(),
            themes: Vec::new(),
            package: format!("{CATALOG_ROOT}arcade/1.0.0/package.json"),
            package_signature: String::from("bm90IGEgc2lnbmF0dXJl"),
        };
        // A signature that isn't one is refused before the package is read.
        assert!(verify_package(&entry, package().to_string().as_bytes(), "bm90IGEga2V5").is_err());
    }

    /// Installed packages are read from their folder, by name, skipping what isn't one; saving or removing one is
    /// seen at once, and counted as a change.
    #[test]
    fn installed_packages_are_read_from_their_folder_and_changes_are_counted() {
        // (A folder of the test's own, removed however the test ends)
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("themes");
        let before = changes();
        save(&folder, "arcade", package().to_string().as_bytes()).unwrap();
        assert!(changes() > before);
        let mut gems = package();
        gems["id"] = Value::from("gems");
        gems["name"] = Value::from("Gems & Metals");
        save(&folder, "gems", gems.to_string().as_bytes()).unwrap();
        fs::write(folder.join("broken.json"), "{").unwrap();
        fs::write(folder.join("notes.txt"), "x").unwrap();
        let names: Vec<String> = read_installed(&folder).into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Arcade", "Gems & Metals"]);
        let before = changes();
        remove(&folder, "gems").unwrap();
        assert!(changes() > before);
        assert_eq!(read_installed(&folder).len(), 1);
    }

    #[test]
    fn the_catalog_skips_entries_it_cannot_read_and_keeps_its_themes_to_show() {
        let mut entry = package();
        entry["package"] = Value::from("x");
        entry["packageSignature"] = Value::from("y");
        let body = serde_json::json!([entry, { "id": "new-kind" }]);
        let entries = read_catalog(body.to_string().as_bytes()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].themes[0].name, "Vector");
    }
}
