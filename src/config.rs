//! Optional TOML configuration file (`--config` / `PELLICULE_CONFIG`).
//!
//! Keys are the long option names with `_` instead of `-`. Precedence, from
//! strongest to weakest: command line, environment variables, configuration
//! file, built-in defaults.

use std::net::IpAddr;
use std::path::{Path, PathBuf};

use clap::ArgMatches;
use clap::parser::ValueSource;
use serde::Deserialize;

#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
    pub root: Option<PathBuf>,
    pub ip: Option<IpAddr>,
    pub port: Option<u16>,
    pub title: Option<String>,
    pub secret: Option<String>,
    pub cache_dir: Option<PathBuf>,
    pub no_cache: Option<bool>,
    pub password_hash: Option<String>,
    pub confidential: Option<bool>,
    pub session_hours: Option<u64>,
    pub session_max_days: Option<u64>,
    pub ffmpeg: Option<String>,
    pub ffprobe: Option<String>,
}

impl ConfigFile {
    /// Reads and validates a configuration file. Relative paths inside it are
    /// resolved against the file's own folder, not the working directory.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("impossible de lire {} : {e}", path.display()))?;
        let mut cfg: ConfigFile = toml::from_str(&text)
            .map_err(|e| format!("{} : {}", path.display(), e.to_string().trim_end()))?;
        let base = path.parent().unwrap_or(Path::new("."));
        let anchor = |p: &mut Option<PathBuf>| {
            if let Some(p) = p.as_mut().filter(|p| p.is_relative()) {
                *p = base.join(&*p);
            }
        };
        anchor(&mut cfg.root);
        anchor(&mut cfg.cache_dir);
        if cfg.secret.is_some() || cfg.password_hash.is_some() {
            warn_if_readable_by_others(path);
        }
        Ok(cfg)
    }
}

#[cfg(unix)]
fn warn_if_readable_by_others(path: &Path) {
    use std::os::unix::fs::MetadataExt;
    if let Ok(meta) = std::fs::metadata(path)
        && meta.mode() & 0o077 != 0
    {
        eprintln!(
            "⚠ {} contient le secret ou le hash du mot de passe et reste lisible par d'autres comptes (chmod 600 conseillé).",
            path.display()
        );
    }
}

#[cfg(not(unix))]
fn warn_if_readable_by_others(_: &Path) {}

/// Value of option `id`: from the command line or the environment when given
/// there, else from the file, else the parsed value (i.e. the default).
pub fn pick<T>(matches: &ArgMatches, id: &str, parsed: T, file: Option<T>) -> T {
    match matches.value_source(id) {
        Some(ValueSource::CommandLine | ValueSource::EnvVariable) => parsed,
        _ => file.unwrap_or(parsed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(name: &str, content: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pellicule-cfg-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("pellicule.toml");
        std::fs::write(&f, content).unwrap();
        f
    }

    #[test]
    fn parses_all_keys_and_anchors_paths() {
        let f = write(
            "ok",
            r#"
            root = "photos"
            ip = "0.0.0.0"
            port = 9000
            title = "Nos souvenirs"
            secret = "s"
            cache_dir = "/var/cache/pellicule"
            no_cache = false
            password_hash = "$argon2id$v=19$m=19456,t=2,p=1$abc$def"
            confidential = true
            ffmpeg = "/opt/ffmpeg/bin/ffmpeg"
            ffprobe = "/opt/ffmpeg/bin/ffprobe"
            "#,
        );
        let cfg = ConfigFile::load(&f).unwrap();
        assert_eq!(cfg.root, Some(f.parent().unwrap().join("photos")));
        assert_eq!(cfg.cache_dir, Some(PathBuf::from("/var/cache/pellicule")));
        assert_eq!(cfg.port, Some(9000));
        assert_eq!(cfg.confidential, Some(true));
        assert!(cfg.password_hash.unwrap().starts_with("$argon2id$"));
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }

    #[test]
    fn rejects_unknown_keys_and_bad_values() {
        let f = write("bad", "prot = 9000\n");
        let err = ConfigFile::load(&f).unwrap_err();
        assert!(err.contains("prot"), "{err}");
        let f = write("bad", "port = \"huit mille\"\n");
        assert!(ConfigFile::load(&f).is_err());
        let f = write("bad", "ip = \"pas une ip\"\n");
        assert!(ConfigFile::load(&f).is_err());
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }

    #[test]
    fn empty_file_is_fine() {
        let f = write("empty", "# rien\n");
        assert_eq!(ConfigFile::load(&f).unwrap(), ConfigFile::default());
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }
}
