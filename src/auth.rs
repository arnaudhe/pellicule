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
/// Default inactivity limit of a session, in hours.
pub const DEFAULT_SESSION_HOURS: u64 = 48;
/// Default absolute limit since login, in days.
pub const DEFAULT_SESSION_MAX_DAYS: u64 = 30;

/// Failed attempts allowed per client before being locked out for a while.
const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(10 * 60);

pub struct Auth {
    hash: String,
    key: [u8; 32],
    failures: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    /// Sliding lifetime: a session expires after this long without activity.
    idle_secs: u64,
    /// Absolute lifetime: never renewed past `login + max_secs`.
    max_secs: u64,
}

/// A valid session, as read from its cookie.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Session {
    pub login: u64,
    pub expiry: u64,
}

impl Auth {
    /// Validates the PHC string and loads (or creates) the session key.
    pub fn new(
        hash: String,
        key_dir: Option<&Path>,
        idle_hours: u64,
        max_days: u64,
    ) -> Result<Self, String> {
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
            idle_secs: idle_hours.max(1).saturating_mul(3600),
            max_secs: max_days.max(1).saturating_mul(86_400),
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

    /// Token `<login>.<expiry>.<mac>` and its cookie lifetime in seconds.
    /// The expiry slides with activity but never passes `login + max`.
    fn token_at(&self, login: u64, now: u64) -> (String, u64) {
        let expiry = now
            .saturating_add(self.idle_secs)
            .min(login.saturating_add(self.max_secs));
        let payload = format!("{login}.{expiry}");
        // Binding the hash makes every session invalid when the password changes.
        let mac = self.mac(&format!("{payload}|{}", self.hash));
        (format!("{payload}.{mac}"), expiry.saturating_sub(now))
    }

    /// Token for a fresh login.
    pub fn new_session(&self) -> (String, u64) {
        let t = now();
        self.token_at(t, t)
    }

    pub fn check(&self, token: &str) -> Option<Session> {
        self.check_at(token, now())
    }

    fn check_at(&self, token: &str, now: u64) -> Option<Session> {
        let (payload, mac) = token.rsplit_once('.')?;
        let (login, expiry) = payload.split_once('.')?;
        let session = Session {
            login: login.parse().ok()?,
            expiry: expiry.parse().ok()?,
        };
        if session.expiry <= now || now >= session.login.saturating_add(self.max_secs) {
            return None;
        }
        let expected = blake3::keyed_hash(&self.key, format!("{payload}|{}", self.hash).as_bytes());
        let given = URL_SAFE_NO_PAD.decode(mac).ok()?;
        let given = <[u8; 32]>::try_from(given.as_slice()).ok()?;
        // blake3::Hash equality is constant-time.
        (expected == blake3::Hash::from(given)).then_some(session)
    }

    /// A renewed token once half of the inactivity delay has elapsed, so that
    /// the cookie is not rewritten on every request. `None` if not needed or
    /// if the absolute limit leaves nothing to extend.
    pub fn renewal(&self, s: &Session) -> Option<(String, u64)> {
        self.renewal_at(s, now())
    }

    fn renewal_at(&self, s: &Session, now: u64) -> Option<(String, u64)> {
        if s.expiry.saturating_sub(now) > self.idle_secs / 2 {
            return None;
        }
        let (token, max_age) = self.token_at(s.login, now);
        (now.saturating_add(max_age) > s.expiry.saturating_add(60)).then_some((token, max_age))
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
    // The folder is private (checked by cache::prepare); the file is 0600 anyway.
    let key = random_key();
    if let Err(e) = crate::cache::write_atomic(&file, &key) {
        eprintln!(
            "⚠ clé de session non enregistrée ({e}) : les sessions ne survivront pas au redémarrage."
        );
    }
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
        let auth = Auth::new(hash, None, 48, 30).unwrap();
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        assert!(!auth.verify(ip, "mauvais"));
        assert!(auth.verify(ip, "tournesol"));

        let (s, max_age) = auth.new_session();
        assert_eq!(max_age, 48 * 3600);
        assert!(auth.check(&s).is_some());
        let (payload, mac) = s.rsplit_once('.').unwrap();
        let (login, exp) = payload.split_once('.').unwrap();
        let forged = format!("{login}.{}.{mac}", exp.parse::<u64>().unwrap() + 1000);
        assert!(auth.check(&forged).is_none());
        let older_login = format!("{}.{exp}.{mac}", login.parse::<u64>().unwrap() - 1000);
        assert!(auth.check(&older_login).is_none());
        assert!(auth.check("garbage").is_none());
        assert!(auth.check("1.2.3").is_none());

        let other = Auth::new(
            Argon2::default().hash_password(b"x").unwrap().to_string(),
            None,
            48,
            30,
        )
        .unwrap();
        assert!(other.check(&s).is_none());
    }

    #[test]
    fn sliding_sessions_with_absolute_limit() {
        let hash = Argon2::default().hash_password(b"a").unwrap().to_string();
        let auth = Auth::new(hash, None, 48, 30).unwrap();
        let h = 3600;
        let t0 = 1_800_000_000;
        let (tok, _) = auth.token_at(t0, t0);
        let s = auth.check_at(&tok, t0).unwrap();
        assert_eq!(s.expiry, t0 + 48 * h);

        // Fresh session: no renewal; past half of the delay: renewed for 48 h.
        assert!(auth.renewal_at(&s, t0 + 10 * h).is_none());
        let (tok2, age) = auth.renewal_at(&s, t0 + 30 * h).unwrap();
        assert_eq!(age, 48 * h);
        let s2 = auth.check_at(&tok2, t0 + 30 * h).unwrap();
        assert_eq!((s2.login, s2.expiry), (t0, t0 + 78 * h));

        // Without activity, it expires.
        assert!(auth.check_at(&tok, t0 + 48 * h).is_none());

        // Used every day: still alive on day 29, never past day 30.
        let mut cur = s;
        let mut tok = tok;
        for day in 1..=29 {
            let t = t0 + day * 24 * h;
            cur = auth.check_at(&tok, t).expect("session vivante");
            if let Some((next, _)) = auth.renewal_at(&cur, t) {
                tok = next;
            }
        }
        let end = t0 + 30 * 24 * h;
        assert!(auth.check_at(&tok, end - 1).is_some());
        assert!(
            auth.check_at(&tok, end).is_none(),
            "limite absolue de 30 jours"
        );
        assert!(
            auth.renewal_at(&auth.check_at(&tok, end - 1).unwrap(), end - 1)
                .is_none()
        );
        let _ = cur;
    }

    #[test]
    fn lockout() {
        let hash = Argon2::default().hash_password(b"a").unwrap().to_string();
        let auth = Auth::new(hash, None, 48, 30).unwrap();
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
        assert!(Auth::new("motdepasse".into(), None, 48, 30).is_err());
    }
}
