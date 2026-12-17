use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

const APP_DIR: &str = "mcp-browser-bridge";

/// Carpeta de datos de la aplicación (%LOCALAPPDATA%\mcp-browser-bridge en Windows).
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("MBB_DATA_DIR") {
        return PathBuf::from(d);
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    base.unwrap_or_else(|| PathBuf::from(".")).join(APP_DIR)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    /// "auto" | "chrome" | "edge" | "brave" | "chromium"
    #[serde(default = "default_browser")]
    pub browser: String,
    /// Ruta explícita al ejecutable del navegador (opcional).
    #[serde(default)]
    pub browser_path: Option<String>,
    #[serde(default = "default_profile")]
    pub default_profile: String,
    /// perfil -> carpeta (absoluta o relativa a data/profiles)
    #[serde(default)]
    pub profiles: HashMap<String, String>,
    /// perfil -> subcarpeta del navegador (Default, Profile 2, ...) cuando la carpeta es un User Data completo
    #[serde(default)]
    pub profile_dirs: HashMap<String, String>,
    /// host (p. ej. "ebay.com") -> perfil/cuenta
    #[serde(default)]
    pub site_profiles: HashMap<String, String>,
    #[serde(default = "default_max_chars")]
    pub max_chars: usize,
    /// true: usar el Chrome real del usuario (depuracion remota oficial) en vez de un perfil propio de la app.
    #[serde(default)]
    pub chrome_real: bool,
}

fn default_browser() -> String {
    "auto".into()
}
fn default_profile() -> String {
    "default".into()
}
fn default_max_chars() -> usize {
    100_000
}

impl Default for Config {
    fn default() -> Self {
        Self {
            browser: default_browser(),
            browser_path: None,
            default_profile: default_profile(),
            profiles: HashMap::new(),
            profile_dirs: HashMap::new(),
            site_profiles: HashMap::new(),
            max_chars: default_max_chars(),
            chrome_real: false,
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        data_dir().join("config.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn profile_for_host(&self, host: &str) -> String {
        let host = host.to_ascii_lowercase();
        let mut best: Option<(usize, String)> = None;
        for (k, v) in &self.site_profiles {
            let k = k.to_ascii_lowercase();
            if host == k || host.ends_with(&format!(".{k}")) {
                let mejor = match &best {
                    Some((l, _)) => k.len() > *l,
                    None => true,
                };
                if mejor {
                    best = Some((k.len(), v.clone()));
                }
            }
        }
        best.map(|(_, v)| v).unwrap_or_else(|| self.default_profile.clone())
    }

    pub fn profile_dir(&self, name: &str) -> PathBuf {
        if let Some(d) = self.profiles.get(name) {
            let p = PathBuf::from(d);
            if p.is_absolute() {
                p
            } else {
                data_dir().join("profiles").join(p)
            }
        } else {
            data_dir().join("profiles").join(name)
        }
    }

    pub fn save(&self) {
        let p = Self::path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(p, s + "\n");
        }
    }

    /// Subcarpeta del navegador para un perfil (Default si no se indica).
    pub fn profile_directory(&self, name: &str) -> String {
        self.profile_dirs
            .get(name)
            .cloned()
            .unwrap_or_else(|| "Default".to_string())
    }

    pub fn known_profiles(&self) -> Vec<String> {
        let mut set = std::collections::BTreeSet::new();
        set.insert(self.default_profile.clone());
        for k in self.profiles.keys() {
            set.insert(k.clone());
        }
        for k in self.profile_dirs.keys() {
            set.insert(k.clone());
        }
        for v in self.site_profiles.values() {
            set.insert(v.clone());
        }
        set.into_iter().collect()
    }
}

/// Extrae el host de una URL http(s) sin dependencias externas.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?;
    if host.is_empty() {
        return None;
    }
    Some(host.to_ascii_lowercase())
}
