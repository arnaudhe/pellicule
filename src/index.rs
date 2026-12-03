//! Opaque identifiers for files and folders.
//!
//! Every path below the root is identified by a short, URL-safe token derived
//! from a keyed BLAKE3 hash of its relative path. Tokens are stable across
//! restarts (as long as the secret does not change) and reveal nothing about
//! the underlying path. The server keeps a token → path table, filled by a
//! full scan at startup and refreshed on demand.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use crate::media::{self, Kind};

pub struct Index {
    root: PathBuf,
    key: [u8; 32],
    map: RwLock<HashMap<String, PathBuf>>,
    last_scan: RwLock<Option<Instant>>,
}

/// Minimum delay between two full rescans triggered by unknown ids.
const RESCAN_COOLDOWN: Duration = Duration::from_secs(10);

impl Index {
    pub fn new(root: PathBuf, secret: &str) -> Self {
        let key = blake3::derive_key("pellicule 2026 path identifiers", secret.as_bytes());
        Index {
            root,
            key,
            map: RwLock::new(HashMap::new()),
            last_scan: RwLock::new(None),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Token for a path relative to the root (`""` is the root itself).
    pub fn id_of(&self, rel: &Path) -> String {
        let normalized = rel_to_string(rel);
        let hash = blake3::keyed_hash(&self.key, normalized.as_bytes());
        URL_SAFE_NO_PAD.encode(&hash.as_bytes()[..12])
    }

    /// Registers a relative path and returns its token.
    pub fn register(&self, rel: &Path) -> String {
        let id = self.id_of(rel);
        let mut map = self.map.write().unwrap();
        map.entry(id.clone()).or_insert_with(|| rel.to_path_buf());
        id
    }

    pub fn root_id(&self) -> String {
        self.register(Path::new(""))
    }

    /// Path of a known token, without triggering a rescan.
    pub fn lookup(&self, id: &str) -> Option<PathBuf> {
        self.map.read().unwrap().get(id).cloned()
    }

    /// Resolves a token to a relative path, rescanning the tree if needed.
    pub fn resolve(&self, id: &str) -> Option<PathBuf> {
        if !is_valid_token(id) {
            return None;
        }
        if let Some(p) = self.map.read().unwrap().get(id) {
            return Some(p.clone());
        }
        let can_rescan = match *self.last_scan.read().unwrap() {
            Some(t) => t.elapsed() > RESCAN_COOLDOWN,
            None => true,
        };
        if can_rescan {
            self.scan();
            return self.map.read().unwrap().get(id).cloned();
        }
        None
    }

    /// Time elapsed since the last full scan.
    pub fn scan_age(&self) -> Option<Duration> {
        self.last_scan.read().unwrap().map(|t| t.elapsed())
    }

    /// All indexed (id, relative path) pairs accepted by `pred`.
    pub fn find(&self, pred: impl Fn(&Path) -> bool) -> Vec<(String, PathBuf)> {
        self.map
            .read()
            .unwrap()
            .iter()
            .filter(|(_, p)| pred(p))
            .map(|(id, p)| (id.clone(), p.clone()))
            .collect()
    }

    /// Full recursive scan of the root folder.
    pub fn scan(&self) -> usize {
        *self.last_scan.write().unwrap() = Some(Instant::now());
        let mut found = Vec::new();
        found.push(PathBuf::new());
        let mut stack = vec![PathBuf::new()];
        while let Some(rel) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(self.root.join(&rel)) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                if is_hidden(&name.to_string_lossy()) {
                    continue;
                }
                let child = rel.join(&name);
                let Ok(meta) = std::fs::metadata(entry.path()) else {
                    continue;
                };
                if meta.is_dir() {
                    stack.push(child.clone());
                    found.push(child);
                } else if media::kind_of(&child) != Kind::Other || media::is_subtitle(&child) {
                    found.push(child);
                }
            }
        }
        let count = found.len();
        let mut map = self.map.write().unwrap();
        for rel in found {
            let id = self.id_of(&rel);
            map.insert(id, rel);
        }
        count
    }

    /// Absolute path for a relative one, refusing anything escaping the root.
    pub fn absolute(&self, rel: &Path) -> Option<PathBuf> {
        if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return None;
        }
        Some(self.root.join(rel))
    }
}

pub fn is_hidden(name: &str) -> bool {
    name.starts_with('.') || name == "@eaDir" || name == "#recycle" || name == "$RECYCLE.BIN"
}

fn is_valid_token(id: &str) -> bool {
    id.len() == 16
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn rel_to_string(rel: &Path) -> String {
    rel.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_stable_and_opaque() {
        let idx = Index::new(PathBuf::from("/tmp"), "s");
        let a = idx.id_of(Path::new("2025/vacances/toto/IMG_01.jpg"));
        let b = idx.id_of(Path::new("2025/vacances/toto/IMG_01.jpg"));
        assert_eq!(a, b);
        assert_eq!(a.len(), 16);
        assert!(is_valid_token(&a));
        assert!(!a.contains("IMG"));
        let other = Index::new(PathBuf::from("/tmp"), "t");
        assert_ne!(a, other.id_of(Path::new("2025/vacances/toto/IMG_01.jpg")));
    }

    #[test]
    fn refuses_escape() {
        let idx = Index::new(PathBuf::from("/tmp"), "s");
        assert!(idx.absolute(Path::new("../etc/passwd")).is_none());
        assert!(idx.absolute(Path::new("a/b.jpg")).is_some());
    }
}
