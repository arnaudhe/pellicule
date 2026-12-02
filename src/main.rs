mod index;
mod media;
mod subs;
mod thumbs;

use std::cmp::Ordering;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use axum::body::Body;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use clap::Parser;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio_util::io::ReaderStream;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use index::{Index, is_hidden};
use media::{Ffmpeg, Kind};

/// Pellicule — galerie photo & vidéo web, sobre et élégante.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    /// Dossier racine contenant les médias
    #[arg(env = "PELLICULE_ROOT")]
    root: PathBuf,

    /// Adresse IP d'écoute
    #[arg(short, long, env = "PELLICULE_IP", default_value = "127.0.0.1")]
    ip: IpAddr,

    /// Port d'écoute
    #[arg(short, long, env = "PELLICULE_PORT", default_value_t = 8080)]
    port: u16,

    /// Titre affiché dans l'interface
    #[arg(short, long, env = "PELLICULE_TITLE", default_value = "Pellicule")]
    title: String,

    /// Secret utilisé pour générer les identifiants opaques des chemins.
    /// Les liens restent stables tant que ce secret ne change pas.
    #[arg(
        short,
        long,
        env = "PELLICULE_SECRET",
        default_value = "",
        hide_env_values = true
    )]
    secret: String,

    /// Dossier de cache des miniatures (défaut : <tmp>/pellicule-cache)
    #[arg(long, env = "PELLICULE_CACHE")]
    cache_dir: Option<PathBuf>,

    /// Désactive le cache disque des miniatures
    #[arg(long)]
    no_cache: bool,

    /// Exécutable ffmpeg
    #[arg(long, env = "PELLICULE_FFMPEG", default_value = "ffmpeg")]
    ffmpeg: String,

    /// Exécutable ffprobe
    #[arg(long, env = "PELLICULE_FFPROBE", default_value = "ffprobe")]
    ffprobe: String,
}

struct AppState {
    title: String,
    index: Index,
    ffmpeg: Ffmpeg,
    thumbs: thumbs::Thumbnailer,
}

type Shared = Arc<AppState>;

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_JS: &str = include_str!("../web/app.js");
const STYLE_CSS: &str = include_str!("../web/style.css");
const FAVICON: &str = include_str!("../web/favicon.svg");

#[tokio::main]
async fn main() {
    let args = Args::parse();

    let root = match std::fs::canonicalize(&args.root) {
        Ok(p) if p.is_dir() => p,
        _ => {
            eprintln!(
                "Erreur : « {} » n'est pas un dossier accessible.",
                args.root.display()
            );
            std::process::exit(1);
        }
    };

    let ffmpeg = Ffmpeg::detect(args.ffmpeg, args.ffprobe).await;
    if !ffmpeg.available {
        eprintln!(
            "⚠ ffmpeg/ffprobe introuvables : lecture limitée aux vidéos compatibles navigateur (mp4, webm…), sans miniatures vidéo."
        );
    }

    let cache_dir = if args.no_cache {
        None
    } else {
        Some(
            args.cache_dir
                .unwrap_or_else(|| std::env::temp_dir().join("pellicule-cache")),
        )
    };

    if args.secret.is_empty() {
        eprintln!("ℹ aucun --secret fourni : les identifiants sont opaques mais déterministes.");
    }

    let index = Index::new(root.clone(), &args.secret);
    let state = Arc::new(AppState {
        title: args.title,
        index,
        ffmpeg,
        thumbs: thumbs::Thumbnailer::new(cache_dir),
    });

    {
        let st = state.clone();
        tokio::task::spawn_blocking(move || {
            let n = st.index.scan();
            println!("  {n} éléments indexés.");
        });
    }

    let app = Router::new()
        .route("/", get(page))
        .route("/d/{id}", get(page))
        .route("/m/{id}", get(page))
        .route(
            "/static/app.js",
            get(|| async { asset(APP_JS, "text/javascript; charset=utf-8") }),
        )
        .route(
            "/static/style.css",
            get(|| async { asset(STYLE_CSS, "text/css; charset=utf-8") }),
        )
        .route(
            "/favicon.svg",
            get(|| async { asset(FAVICON, "image/svg+xml") }),
        )
        .route("/api/dir/{id}", get(api_dir))
        .route("/api/search", get(api_search))
        .route("/api/media/{id}", get(api_media))
        .route("/api/subs/{id}", get(api_subs))
        .route("/api/subs/{id}/embedded/{n}", get(api_embedded_subs))
        .route("/raw/{id}", get(raw))
        .route("/thumb/{id}", get(thumb))
        .route("/stream/{id}", get(stream))
        .with_state(state.clone());

    let addr = SocketAddr::new(args.ip, args.port);
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Erreur : impossible d'écouter sur {addr} : {e}");
            std::process::exit(1);
        }
    };
    println!("🎞  {} — {}", state.title, root.display());
    println!("  http://{addr}/");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .unwrap();
}

// ---------------------------------------------------------------------------
// Helpers

fn asset(body: &'static str, mime: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        body,
    )
        .into_response()
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Resolves an id to (relative, absolute) paths.
fn resolve(st: &AppState, id: &str) -> Result<(PathBuf, PathBuf), StatusCode> {
    let rel = st.index.resolve(id).ok_or(StatusCode::NOT_FOUND)?;
    let abs = st.index.absolute(&rel).ok_or(StatusCode::NOT_FOUND)?;
    Ok((rel, abs))
}

fn file_name(rel: &Path) -> String {
    rel.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Natural, case-insensitive ordering ("IMG_2" < "IMG_10").
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = a.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    a.next();
                }
                let mut nb = String::new();
                while let Some(c) = b.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    b.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Pages

async fn page(State(st): State<Shared>) -> Html<String> {
    let title = html_escape(&st.title);
    Html(
        INDEX_HTML
            .replace("{{TITLE}}", &title)
            .replace("{{ROOT}}", &st.index.root_id()),
    )
}

// ---------------------------------------------------------------------------
// Directory listing

#[derive(Serialize)]
struct Crumb {
    id: String,
    name: String,
}

#[derive(Serialize)]
struct DirEntry {
    id: String,
    name: String,
    count: usize,
}

#[derive(Serialize)]
struct FileEntry {
    id: String,
    name: String,
    kind: Kind,
    size: u64,
    mtime: u64,
}

#[derive(Serialize)]
struct Listing {
    id: String,
    name: String,
    crumbs: Vec<Crumb>,
    dirs: Vec<DirEntry>,
    files: Vec<FileEntry>,
}

// ---------------------------------------------------------------------------
// Search

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
}

#[derive(Serialize)]
struct SearchDir {
    id: String,
    name: String,
    path: String,
    count: usize,
}

#[derive(Serialize)]
struct SearchFile {
    id: String,
    name: String,
    path: String,
    kind: Kind,
}

#[derive(Serialize)]
struct SearchResults {
    query: String,
    dirs: Vec<SearchDir>,
    files: Vec<SearchFile>,
    truncated: bool,
}

const MAX_DIRS: usize = 60;
const MAX_FILES: usize = 400;

/// Lowercases and strips the most common Latin diacritics ("Été" → "ete").
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            '_' | '-' | '.' => ' ',
            c => c,
        })
        .collect()
}

/// Every term must appear in the path, and at least one in the name itself,
/// so that "2025 plage" finds "2025/…/plage.jpg" without listing all of 2025.
fn matches(rel: &Path, terms: &[String]) -> bool {
    let name = fold(&file_name(rel));
    let path = fold(&rel.to_string_lossy());
    terms.iter().all(|t| path.contains(t.as_str()))
        && terms.iter().any(|t| name.contains(t.as_str()))
}

fn parent_label(rel: &Path) -> String {
    rel.parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}

async fn api_search(
    State(st): State<Shared>,
    Query(q): Query<SearchQuery>,
) -> Result<Json<SearchResults>, StatusCode> {
    let query = q.q.trim().to_string();
    let terms: Vec<String> = fold(&query)
        .split_whitespace()
        .map(str::to_string)
        .collect();
    if terms.is_empty() {
        return Ok(Json(SearchResults {
            query,
            dirs: vec![],
            files: vec![],
            truncated: false,
        }));
    }
    // Keep the index reasonably fresh without slowing the request down.
    if st
        .index
        .scan_age()
        .is_none_or(|a| a > std::time::Duration::from_secs(120))
    {
        let st = st.clone();
        tokio::task::spawn_blocking(move || st.index.scan());
    }
    let st2 = st.clone();
    tokio::task::spawn_blocking(move || {
        let first = terms[0].clone();
        let mut found = st2
            .index
            .find(|rel| !rel.as_os_str().is_empty() && matches(rel, &terms));
        // Best matches first: name starting with the query, then shallow paths.
        found.sort_by(|(_, a), (_, b)| {
            let sa = !fold(&file_name(a)).starts_with(&first);
            let sb = !fold(&file_name(b)).starts_with(&first);
            sa.cmp(&sb)
                .then_with(|| a.components().count().cmp(&b.components().count()))
                .then_with(|| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()))
        });
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        let mut truncated = false;
        for (id, rel) in found {
            let Some(abs) = st2.index.absolute(&rel) else {
                continue;
            };
            let Ok(meta) = std::fs::metadata(&abs) else {
                continue;
            };
            if meta.is_dir() {
                if dirs.len() >= MAX_DIRS {
                    truncated = true;
                    continue;
                }
                dirs.push(SearchDir {
                    id,
                    name: file_name(&rel),
                    path: parent_label(&rel),
                    count: count_media(&abs),
                });
            } else {
                let kind = media::kind_of(&rel);
                if kind == Kind::Other {
                    continue;
                }
                if files.len() >= MAX_FILES {
                    truncated = true;
                    break;
                }
                files.push(SearchFile {
                    id,
                    name: file_name(&rel),
                    path: parent_label(&rel),
                    kind,
                });
            }
        }
        Ok(Json(SearchResults {
            query,
            dirs,
            files,
            truncated,
        }))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

fn count_media(abs: &Path) -> usize {
    std::fs::read_dir(abs)
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    let n = e.file_name();
                    let n = n.to_string_lossy();
                    !is_hidden(&n)
                        && (e.path().is_dir() || media::kind_of(Path::new(&*n)) != Kind::Other)
                })
                .count()
        })
        .unwrap_or(0)
}

async fn api_dir(
    State(st): State<Shared>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<Listing>, StatusCode> {
    let (rel, abs) = resolve(&st, &id)?;
    let st2 = st.clone();
    tokio::task::spawn_blocking(move || {
        if !abs.is_dir() {
            return Err(StatusCode::NOT_FOUND);
        }
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&abs)
            .map_err(|_| StatusCode::FORBIDDEN)?
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_hidden(&name) {
                continue;
            }
            let child_rel = rel.join(&name);
            let Ok(meta) = std::fs::metadata(entry.path()) else {
                continue;
            };
            if meta.is_dir() {
                dirs.push(DirEntry {
                    id: st2.index.register(&child_rel),
                    count: count_media(&entry.path()),
                    name,
                });
            } else {
                let kind = media::kind_of(&child_rel);
                if kind == Kind::Other {
                    if media::is_subtitle(&child_rel) {
                        st2.index.register(&child_rel);
                    }
                    continue;
                }
                files.push(FileEntry {
                    id: st2.index.register(&child_rel),
                    name,
                    kind,
                    size: meta.len(),
                    mtime: meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0),
                });
            }
        }
        dirs.sort_by(|a, b| natural_cmp(&a.name, &b.name));
        files.sort_by(|a, b| natural_cmp(&a.name, &b.name));

        let mut crumbs = vec![Crumb {
            id: st2.index.root_id(),
            name: st2.title.clone(),
        }];
        let mut acc = PathBuf::new();
        for comp in rel.components() {
            acc.push(comp);
            crumbs.push(Crumb {
                id: st2.index.register(&acc),
                name: file_name(&acc),
            });
        }
        let name = crumbs.last().map(|c| c.name.clone()).unwrap_or_default();
        Ok(Json(Listing {
            id,
            name,
            crumbs,
            dirs,
            files,
        }))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

// ---------------------------------------------------------------------------
// Media details

#[derive(Serialize)]
struct SubTrack {
    label: String,
    url: String,
}

#[derive(Serialize)]
struct VideoInfo {
    /// "direct": the browser plays the file; "transcode": streamed via ffmpeg.
    mode: &'static str,
    duration: Option<f64>,
    width: Option<u64>,
    height: Option<u64>,
    subtitles: Vec<SubTrack>,
    can_transcode: bool,
}

#[derive(Serialize)]
struct MediaInfo {
    id: String,
    name: String,
    kind: Kind,
    parent: String,
    size: u64,
    video: Option<VideoInfo>,
}

/// Finds sidecar subtitle files for a video: `film.srt`, `film.fr.srt`…
fn sidecar_subs(st: &AppState, rel: &Path, abs: &Path) -> Vec<SubTrack> {
    let Some(dir) = abs.parent() else {
        return vec![];
    };
    let rel_dir = rel.parent().unwrap_or(Path::new(""));
    let stem = abs
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mut all = Vec::new();
    let mut videos = 0;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if media::kind_of(&p) == Kind::Video {
            videos += 1;
        }
        if media::is_subtitle(&p) {
            all.push(e.file_name().to_string_lossy().into_owned());
        }
    }
    all.sort_by(|a, b| natural_cmp(a, b));
    let mut matched: Vec<(String, String)> = all
        .iter()
        .filter_map(|name| {
            let s = Path::new(name).file_stem()?.to_string_lossy().to_string();
            let lower = s.to_lowercase();
            lower.starts_with(&stem).then(|| {
                let rest = s[stem.len().min(s.len())..]
                    .trim_matches(|c: char| c == '.' || c == '_' || c == '-' || c == ' ')
                    .to_string();
                (name.clone(), rest)
            })
        })
        .collect();
    // A lone video in a folder gets all the subtitles found next to it.
    if matched.is_empty() && videos == 1 {
        matched = all
            .iter()
            .map(|n| {
                (
                    n.clone(),
                    Path::new(n)
                        .file_stem()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                )
            })
            .collect();
    }
    matched
        .into_iter()
        .map(|(name, label)| {
            let id = st.index.register(&rel_dir.join(&name));
            SubTrack {
                label: if label.is_empty() {
                    "Sous-titres".into()
                } else {
                    label
                },
                url: format!("/api/subs/{id}"),
            }
        })
        .collect()
}

async fn api_media(
    State(st): State<Shared>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<MediaInfo>, StatusCode> {
    let (rel, abs) = resolve(&st, &id)?;
    let meta = tokio::fs::metadata(&abs)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let kind = media::kind_of(&rel);
    if !meta.is_file() || kind == Kind::Other {
        return Err(StatusCode::NOT_FOUND);
    }
    let parent = st.index.register(rel.parent().unwrap_or(Path::new("")));
    let video = if kind == Kind::Video {
        let probe = st.ffmpeg.probe(&abs).await;
        let direct = match &probe {
            Some(p) => p.browser_compatible(&abs),
            None => matches!(
                media::ext(&abs).as_str(),
                "mp4" | "m4v" | "webm" | "ogv" | "mov"
            ),
        };
        let mut subtitles = {
            let (st, rel, abs) = (st.clone(), rel.clone(), abs.clone());
            tokio::task::spawn_blocking(move || sidecar_subs(&st, &rel, &abs))
                .await
                .unwrap_or_default()
        };
        if let Some(p) = &probe {
            for s in &p.subtitles {
                subtitles.push(SubTrack {
                    label: format!("{} (intégré)", s.label),
                    url: format!("/api/subs/{id}/embedded/{}", s.index),
                });
            }
        }
        Some(VideoInfo {
            mode: if direct || !st.ffmpeg.available {
                "direct"
            } else {
                "transcode"
            },
            duration: probe.as_ref().and_then(|p| p.duration),
            width: probe.as_ref().and_then(|p| p.width),
            height: probe.as_ref().and_then(|p| p.height),
            subtitles,
            can_transcode: st.ffmpeg.available,
        })
    } else {
        None
    };
    Ok(Json(MediaInfo {
        name: file_name(&rel),
        id,
        kind,
        parent,
        size: meta.len(),
        video,
    }))
}

// ---------------------------------------------------------------------------
// Subtitles

async fn api_subs(
    State(st): State<Shared>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<Vec<subs::Cue>>, StatusCode> {
    let (rel, abs) = resolve(&st, &id)?;
    if !media::is_subtitle(&rel) {
        return Err(StatusCode::NOT_FOUND);
    }
    let bytes = tokio::fs::read(&abs)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    Ok(Json(subs::parse(&subs::decode(&bytes))))
}

async fn api_embedded_subs(
    State(st): State<Shared>,
    UrlPath((id, n)): UrlPath<(String, usize)>,
) -> Result<Json<Vec<subs::Cue>>, StatusCode> {
    let (rel, abs) = resolve(&st, &id)?;
    if media::kind_of(&rel) != Kind::Video {
        return Err(StatusCode::NOT_FOUND);
    }
    let bytes = st
        .ffmpeg
        .extract_subtitle(&abs, n)
        .await
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(subs::parse(&subs::decode(&bytes))))
}

// ---------------------------------------------------------------------------
// Files, thumbnails, streams

#[derive(Deserialize)]
struct RawQuery {
    #[serde(default)]
    download: Option<u8>,
}

async fn raw(
    State(st): State<Shared>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<RawQuery>,
    req: Request,
) -> Result<Response, StatusCode> {
    let (rel, abs) = resolve(&st, &id)?;
    let kind = media::kind_of(&rel);
    if kind == Kind::Other || !abs.is_file() {
        return Err(StatusCode::NOT_FOUND);
    }
    let download = q.download.unwrap_or(0) == 1;

    if kind == Kind::Image && !media::is_web_image(&rel) && !download {
        let jpeg = st
            .ffmpeg
            .convert_image(&abs)
            .await
            .ok_or(StatusCode::UNSUPPORTED_MEDIA_TYPE)?;
        return Ok((
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "private, max-age=86400"),
            ],
            jpeg,
        )
            .into_response());
    }

    let mut res = ServeFile::new(&abs)
        .oneshot(req)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Body::new);
    let headers = res.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    if download {
        let name = file_name(&rel).replace(['"', '\\', '\r', '\n'], "_");
        let ascii: String = name
            .chars()
            .map(|c| if c.is_ascii() { c } else { '_' })
            .collect();
        let encoded: String = name
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect();
        if let Ok(v) = HeaderValue::from_str(&format!(
            "attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}"
        )) {
            headers.insert(header::CONTENT_DISPOSITION, v);
        }
    }
    Ok(res)
}

/// First media found in a folder (searching a couple of levels deep).
fn folder_cover(abs: &Path, depth: u8) -> Option<PathBuf> {
    let mut entries: Vec<_> = std::fs::read_dir(abs)
        .ok()?
        .flatten()
        .filter(|e| !is_hidden(&e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .collect();
    entries.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    entries
        .iter()
        .find(|p| p.is_file() && media::kind_of(p) == Kind::Image)
        .or_else(|| {
            entries
                .iter()
                .find(|p| p.is_file() && media::kind_of(p) == Kind::Video)
        })
        .cloned()
        .or_else(|| {
            (depth > 0)
                .then(|| {
                    entries
                        .iter()
                        .filter(|p| p.is_dir())
                        .find_map(|d| folder_cover(d, depth - 1))
                })
                .flatten()
        })
}

async fn thumb(
    State(st): State<Shared>,
    UrlPath(id): UrlPath<String>,
) -> Result<Response, StatusCode> {
    let (_, abs) = resolve(&st, &id)?;
    let (cache_id, target) = if abs.is_dir() {
        let a = abs.clone();
        let cover = tokio::task::spawn_blocking(move || folder_cover(&a, 2))
            .await
            .ok()
            .flatten()
            .ok_or(StatusCode::NOT_FOUND)?;
        let rel = cover
            .strip_prefix(st.index.root())
            .map_err(|_| StatusCode::NOT_FOUND)?;
        (st.index.id_of(rel), cover)
    } else {
        (id.clone(), abs)
    };
    let bytes = st
        .thumbs
        .get(&cache_id, &target, &st.ffmpeg)
        .await
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "private, max-age=3600"),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Deserialize)]
struct StreamQuery {
    #[serde(default)]
    t: f64,
}

async fn stream(
    State(st): State<Shared>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<StreamQuery>,
) -> Result<Response, StatusCode> {
    let (rel, abs) = resolve(&st, &id)?;
    if media::kind_of(&rel) != Kind::Video || !st.ffmpeg.available {
        return Err(StatusCode::NOT_FOUND);
    }
    let probe = st.ffmpeg.probe(&abs).await.unwrap_or_default();
    let start = if q.t.is_finite() { q.t.max(0.0) } else { 0.0 };
    let mut child = st
        .ffmpeg
        .transcode_command(&abs, &probe, start)
        .spawn()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let stdout = child
        .stdout
        .take()
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    // The child process lives as long as the response body: when the client
    // goes away the body is dropped and ffmpeg is killed (kill_on_drop).
    let body = ReaderStream::with_capacity(stdout, 64 * 1024).map(move |chunk| {
        let _keep_alive = &child;
        chunk
    });
    Ok((
        [
            (header::CONTENT_TYPE, "video/mp4"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(body),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_matching() {
        let t = |q: &str| {
            fold(q)
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let p = Path::new("2025/Vacances Été/IMG_plage-01.jpg");
        assert!(matches(p, &t("plage")));
        assert!(matches(p, &t("ETE plage")));
        assert!(
            !matches(p, &t("2025")),
            "folder-only terms must not match every file"
        );
        assert!(!matches(p, &t("plage hiver")));
    }

    #[test]
    fn natural_sort() {
        let mut v = vec!["IMG_10.jpg", "img_2.jpg", "IMG_1.jpg", "a"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["a", "IMG_1.jpg", "img_2.jpg", "IMG_10.jpg"]);
    }
}
