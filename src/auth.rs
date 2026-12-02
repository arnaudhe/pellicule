//! Optional password protection.
//!
//! The password is given as an Argon2 PHC hash (`$argon2id$v=19$…`), never in
//! clear text. A successful login sets a session cookie made of an expiry
//! timestamp signed with a keyed BLAKE3 MAC. The signing key is random and
//! kept in the cache folder so that sessions survive restarts.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

pub const COOKIE: &str = "pellicule_session";
pub const SESSION_DAYS: u64 = 30;

/// Failed attempts allowed per client before being locked out for a while.
const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(10 * 60);

pub struct Auth {
    hash: String,
    key: [u8; 32],
    failures: Mutex<HashMap<IpAddr, (u32, Instant)>>,
}

impl Auth {
    /// Validates the PHC string and loads (or creates) the session key.
    pub fn new(hash: String, key_dir: Option<&Path>) -> Result<Self, String> {
        let parsed = PasswordHash::new(&hash).map_err(|e| format!("hash Argon2 invalide : {e}"))?;
        if !parsed.algorithm.as_str().starts_with("argon2") {
            return Err(format!(
                "algorithme « {} » non pris en charge (argon2 attendu)",
                parsed.algorithm
            ));
        }
        Ok(Auth {
            hash,
            key: load_or_create_key(key_dir),
            failures: Mutex::new(HashMap::new()),
        })
    }

    /// Whether `ip` is currently locked out after too many failures.
    pub fn locked(&self, ip: IpAddr) -> bool {
        let mut f = self.failures.lock().unwrap();
        match f.get(&ip) {
            Some((n, since)) if since.elapsed() < LOCKOUT => *n >= MAX_FAILURES,
            Some(_) => {
                f.remove(&ip);
                false
            }
            None => false,
        }
    }

    /// Checks a password (CPU-heavy: call from a blocking task).
    pub fn verify(&self, ip: IpAddr, password: &str) -> bool {
        let ok = Argon2::default()
            .verify_password(password.as_bytes(), self.hash.as_str())
            .is_ok();
        let mut f = self.failures.lock().unwrap();
        if ok {
            f.remove(&ip);
        } else {
            let entry = f.entry(ip).or_insert((0, Instant::now()));
            if entry.1.elapsed() >= LOCKOUT {
                *entry = (0, Instant::now());
            }
            entry.0 += 1;
            // Keep the table small.
            if f.len() > 10_000 {
                f.retain(|_, (_, t)| t.elapsed() < LOCKOUT);
            }
        }
        ok
    }

    fn mac(&self, payload: &str) -> String {
        let h = blake3::keyed_hash(&self.key, payload.as_bytes());
        URL_SAFE_NO_PAD.encode(h.as_bytes())
    }

    /// A new session token: `<expiry>.<mac>`.
    pub fn new_session(&self) -> String {
        let expiry = now() + SESSION_DAYS * 86_400;
        // Binding the hash makes every session invalid when the password changes.
        let payload = format!("{expiry}");
        format!(
            "{payload}.{}",
            self.mac(&format!("{payload}|{}", self.hash))
        )
    }

    pub fn valid_session(&self, token: &str) -> bool {
        let Some((payload, mac)) = token.split_once('.') else {
            return false;
        };
        let Ok(expiry) = payload.parse::<u64>() else {
            return false;
        };
        if expiry < now() {
            return false;
        }
        let expected = blake3::keyed_hash(&self.key, format!("{payload}|{}", self.hash).as_bytes());
        let Ok(given) = URL_SAFE_NO_PAD.decode(mac) else {
            return false;
        };
        let Ok(given) = <[u8; 32]>::try_from(given.as_slice()) else {
            return false;
        };
        // blake3::Hash equality is constant-time.
        expected == blake3::Hash::from(given)
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn random_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).expect("générateur aléatoire indisponible");
    key
}

fn load_or_create_key(dir: Option<&Path>) -> [u8; 32] {
    let Some(dir) = dir else { return random_key() };
    let file = dir.join("session.key");
    if let Ok(bytes) = std::fs::read(&file)
        && let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice())
    {
        return key;
    }
    let key = random_key();
    let _ = std::fs::create_dir_all(dir);
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&file)
        {
            let _ = f.write_all(&key);
        }
    }
    #[cfg(not(unix))]
    let _ = std::fs::write(&file, key);
    key
}

/// Interactive helper: asks for a password twice and prints its Argon2 hash.
pub fn hash_password_interactive() -> ! {
    use std::io::{BufRead, IsTerminal};
    let password = if std::io::stdin().is_terminal() {
        let a = rpassword::prompt_password("Mot de passe : ").unwrap_or_default();
        let b = rpassword::prompt_password("Confirmation : ").unwrap_or_default();
        if a != b {
            eprintln!("Les mots de passe ne correspondent pas.");
            std::process::exit(1);
        }
        a
    } else {
        // Piped: `echo -n secret | pellicule --hash-password`
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        line.trim_end_matches(['\r', '\n']).to_string()
    };
    if password.is_empty() {
        eprintln!("Mot de passe vide.");
        std::process::exit(1);
    }
    match Argon2::default().hash_password(password.as_bytes()) {
        Ok(h) => {
            println!("{h}");
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("Erreur : {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_and_sessions() {
        let hash = Argon2::default()
            .hash_password(b"tournesol")
            .unwrap()
            .to_string();
        let auth = Auth::new(hash, None).unwrap();
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        assert!(!auth.verify(ip, "mauvais"));
        assert!(auth.verify(ip, "tournesol"));

        let s = auth.new_session();
        assert!(auth.valid_session(&s));
        let (exp, mac) = s.split_once('.').unwrap();
        let forged = format!("{}.{mac}", exp.parse::<u64>().unwrap() + 1000);
        assert!(!auth.valid_session(&forged));
        assert!(!auth.valid_session("garbage"));

        let other = Auth::new(
            Argon2::default().hash_password(b"x").unwrap().to_string(),
            None,
        )
        .unwrap();
        assert!(!other.valid_session(&s));
    }

    #[test]
    fn lockout() {
        let hash = Argon2::default().hash_password(b"a").unwrap().to_string();
        let auth = Auth::new(hash, None).unwrap();
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        for _ in 0..MAX_FAILURES {
            assert!(!auth.locked(ip));
            auth.verify(ip, "b");
        }
        assert!(auth.locked(ip));
        assert!(!auth.locked("10.0.0.2".parse().unwrap()));
    }

    #[test]
    fn rejects_bad_hash() {
        assert!(Auth::new("motdepasse".into(), None).is_err());
    }
}
