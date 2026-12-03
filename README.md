# Pellicule

[![CI](https://github.com/arnaudhe/pellicule/actions/workflows/ci.yml/badge.svg)](https://github.com/arnaudhe/pellicule/actions/workflows/ci.yml)

Galerie web photo & vidéo, sobre et élégante, écrite en Rust. Elle sert le contenu
d'un dossier (et de ses sous-dossiers) dans le navigateur.

## Fonctionnalités

- **Photos** : jpg, png, gif, webp, bmp, svg, avif (+ tiff / heic convertis via ffmpeg),
  miniatures respectant l'orientation EXIF, préchargement des voisines, navigation clavier et tactile.
- **Vidéos** : mp4 / webm / mov lus directement ; **avi, wmv, mkv, flv, mpg, ts, 3gp, vob, rm…**
  convertis à la volée par ffmpeg en H.264/AAC (copie sans réencodage quand c'est possible),
  avec recherche dans la vidéo. Si le navigateur ne sait pas décoder un fichier « compatible »
  (HEVC dans un mp4…), Pellicule bascule automatiquement sur la conversion.
- **Sous-titres** : fichiers `.srt` / `.vtt` à côté de la vidéo (`film.srt`, `film.fr.srt`…),
  encodage UTF-8, UTF-16 ou Windows-1252 détecté ; pistes texte intégrées (mkv, mp4) ;
  choix de la piste et réglage du décalage.
- **Recherche** : champ en haut de page (raccourci `/`) sur les noms de fichiers et de dossiers
  de toute l'arborescence, insensible à la casse et aux accents (« ete » trouve « Été »).
  Plusieurs mots affinent : `2025 plage` trouve les fichiers « plage » rangés sous `2025`.
  Les résultats sont partageables (`/?q=plage`) et la visionneuse navigue dans les résultats.
- **Date du média** dans la visionneuse : date de prise de vue EXIF pour les photos (avec le
  fuseau horaire s'il est enregistré), date d'enregistrement pour les vidéos (métadonnées MP4,
  MOV, MKV, AVI). À défaut, la date de modification du fichier est affichée comme telle
  (« Fichier modifié le … », en italique).
- **Mode confidentiel** (`--confidential`) : dès que l'onglet perd le focus (autre onglet, autre
  fenêtre, mise en veille), un voile opaque masque la galerie, met la vidéo en pause et remplace le
  titre de l'onglet par le titre neutre. Seule la touche **Q** le retire ; les autres touches et
  les clics sont ignorés tant qu'il est affiché.
- **Réglages d'image** : luminosité, gamma, contraste, saturation (curseurs, mémorisés).
- **Mot de passe (optionnel)** : hash Argon2id passé en ligne de commande, page de connexion,
  session prolongée à chaque visite (48 h sans activité, 30 jours au plus depuis la connexion ;
  cookie signé, `HttpOnly`, `SameSite=Lax`), blocage 10 min après
  5 échecs depuis la même adresse.
- **Liens opaques** : chaque fichier / dossier est désigné par un identifiant de 16 caractères
  (BLAKE3 à clé du chemin, encodé base64url), `2025/vacances/toto/IMG_01.jpg` devient un lien de la forme `/m/iVDX8VGFHhtXhXK8`.
  Les liens sont stables entre deux redémarrages ; avec `--secret`, ils ne sont pas devinables.

## Installation

### Binaire précompilé (Linux x64 / arm64)

Chaque release publie des binaires statiques (musl, sans dépendance) :

```bash
curl -L https://github.com/arnaudhe/pellicule/releases/latest/download/pellicule-linux-amd64.tar.gz | tar xz
```

(`pellicule-linux-arm64.tar.gz` pour ARM 64 bits, Raspberry Pi 4/5 compris.) Installez aussi
`ffmpeg` pour les vidéos non natives.

### Docker

L'image (amd64 et arm64) embarque ffmpeg. Montez vos médias dans `/media` (en lecture seule
de préférence) et, si vous le souhaitez, un volume pour le cache des miniatures :

```bash
docker run -d --name pellicule -p 8080:8080 -v /chemin/photos:/media:ro -v pellicule-cache:/cache -e PELLICULE_TITLE="Nos souvenirs" -e PELLICULE_SECRET="une phrase secrète" ghcr.io/arnaudhe/pellicule:latest
```

Pour le cache, préférez un volume nommé comme ci-dessus : un dossier de l'hôte monté sur `/cache`
doit appartenir à l'utilisateur du conteneur (uid 10001), sinon le cache est désactivé.

Avec mot de passe :

```bash
docker run --rm -it ghcr.io/arnaudhe/pellicule:latest --hash-password
```

puis ajoutez `-e PELLICULE_PASSWORD_HASH='$argon2id$…'` à la commande `docker run`.

Avec un fichier de configuration (sans `root` : l'image utilise `/media`) :

```bash
docker run -d --name pellicule -p 8080:8080 -v /chemin/photos:/media:ro -v pellicule-cache:/cache -v /etc/pellicule.toml:/etc/pellicule.toml:ro -e PELLICULE_CONFIG=/etc/pellicule.toml ghcr.io/arnaudhe/pellicule:latest
```

Attention : les variables `PELLICULE_*` définies par l'image (`PELLICULE_IP`, `PELLICULE_PORT`,
`PELLICULE_ROOT`, `PELLICULE_CACHE`) l'emportent sur le fichier ; changez plutôt le port avec
`-p` côté Docker. Le fichier doit être lisible par l'utilisateur du conteneur (uid 10001) :
`sudo chown 10001 /etc/pellicule.toml && sudo chmod 600 /etc/pellicule.toml`.
Tags disponibles : `latest`, `X.Y.Z`, `X.Y`. Pour construire l'image depuis les sources :
`docker build -t pellicule .`

### Depuis les sources

Prérequis :

- Rust ≥ 1.85 (édition 2024)
- `ffmpeg` et `ffprobe` dans le `PATH` (recommandé ; sans eux, seuls les formats natifs du
  navigateur sont lisibles et les vidéos n'ont pas de miniature)

```bash
cargo build --release
```

## Utilisation

```bash
./target/release/pellicule /chemin/vers/photos --ip 0.0.0.0 --port 8080 --title "Nos souvenirs" --secret "une phrase secrète"
```

| Option | Variable d'env. | Défaut | |
|---|---|---|---|
| `<ROOT>` | `PELLICULE_ROOT` | — | dossier racine |
| `-c, --config` | `PELLICULE_CONFIG` | *(aucun)* | fichier de configuration TOML |
| `-i, --ip` | `PELLICULE_IP` | `127.0.0.1` | adresse d'écoute |
| `-p, --port` | `PELLICULE_PORT` | `8080` | port d'écoute |
| `-t, --title` | `PELLICULE_TITLE` | `Pellicule` | titre affiché |
| `-s, --secret` | `PELLICULE_SECRET` | *(vide)* | clé des identifiants opaques |
| `--cache-dir` | `PELLICULE_CACHE` | `~/.cache/pellicule` | cache (miniatures, clé de session) |
| `--no-cache` | | | désactive le cache disque |
| `--password-hash` | `PELLICULE_PASSWORD_HASH` | *(aucun)* | active le mot de passe (hash Argon2) |
| `--hash-password` | | | génère un hash puis quitte |
| `--session-hours` | `PELLICULE_SESSION_HOURS` | `48` | session expirée après ce délai sans activité |
| `--session-max-days` | `PELLICULE_SESSION_MAX_DAYS` | `30` | durée maximale d'une session depuis la connexion |
| `--confidential` | `PELLICULE_CONFIDENTIAL` | désactivé | voile opaque à la perte de focus (`1`, `true`, `yes`, `on`) |
| `--ffmpeg`, `--ffprobe` | `PELLICULE_FFMPEG`, `PELLICULE_FFPROBE` | `ffmpeg`, `ffprobe` | exécutables |

### Fichier de configuration

Toutes ces options peuvent aussi être regroupées dans un fichier TOML :

```bash
pellicule --config /etc/pellicule.toml
```

```toml
root = "/srv/photos"
ip = "0.0.0.0"
title = "Nos souvenirs"
secret = "une phrase secrète"
password_hash = "$argon2id$v=19$m=19456,t=2,p=1$…"
confidential = true
```

- Les clés reprennent le nom long des options, avec `_` au lieu de `-` (`cache_dir`,
  `password_hash`, `no_cache`…). Toutes sont facultatives ; voir
  [`pellicule.example.toml`](pellicule.example.toml) pour la liste commentée.
- Priorité : **ligne de commande > variables d'environnement > fichier > défauts**. On peut
  donc surcharger ponctuellement : `pellicule --config prod.toml --port 9000`.
- Une clé inconnue ou une valeur invalide arrête le démarrage avec un message qui la désigne.
- Les chemins relatifs (`root`, `cache_dir`) sont résolus depuis le dossier du fichier.
- Si le fichier contient `secret` ou `password_hash` et reste lisible par d'autres comptes,
  un avertissement le signale : `chmod 600 pellicule.toml`.

## Protéger par mot de passe

Générez le hash (le mot de passe est demandé deux fois, sans écho) :

```bash
pellicule --hash-password
```

puis passez-le **entre apostrophes** (il contient des `$`) :

```bash
pellicule /chemin/photos --password-hash '$argon2id$v=19$m=19456,t=2,p=1$…'
```

Pour éviter que le hash apparaisse dans la liste des processus, mettez-le plutôt dans le
[fichier de configuration](#fichier-de-configuration) (`password_hash = "…"`) ou dans la
variable d'environnement `PELLICULE_PASSWORD_HASH`.

- La clé qui signe les sessions est conservée dans le dossier de cache (`session.key`) :
  les sessions survivent aux redémarrages. Avec `--no-cache`, elle change à chaque démarrage.
- **Durée des sessions** : une session expire après 48 h sans activité (`--session-hours`).
  Chaque visite la prolonge — le cookie est renouvelé une fois la moitié du délai écoulée, pas
  à chaque requête — mais jamais au-delà de 30 jours après la connexion
  (`--session-max-days`) : il faut alors retaper le mot de passe.
- Changer de mot de passe invalide toutes les sessions existantes.
- Derrière un reverse proxy local, l'adresse du client est lue dans `X-Forwarded-For`
  et le cookie reçoit l'attribut `Secure` si `X-Forwarded-Proto: https`.

## Cache

Le dossier de cache contient les miniatures (`<id>-<version>-400.jpg`) et la clé de session
(`session.key`). La version est une empreinte de la date de modification et de la taille du
fichier : une photo retouchée obtient une nouvelle miniature, et les miniatures périmées (fichier
modifié ou supprimé) sont effacées au démarrage. Par défaut : `$XDG_CACHE_HOME/pellicule`, sinon `~/.cache/pellicule`.

Comme les miniatures montrent les photos et que la clé signe les sessions, le dossier doit être
privé : Pellicule le crée en `0700`, resserre ses droits s'ils sont plus larges, et **refuse**
(cache désactivé, avec un avertissement) un dossier appartenant à un autre utilisateur ou un lien
symbolique — par exemple un dossier créé à l'avance dans `/tmp` par un autre compte. Évitez
`/tmp` pour un service permanent : il est souvent vidé au redémarrage.

### Cache du navigateur

Les adresses des photos, vidéos et miniatures portent la version du fichier (`/raw/<id>?v=…`).
Le navigateur les garde donc en cache sans jamais les redemander, et un fichier remplacé sous le
même nom change d'adresse : la nouvelle version s'affiche immédiatement. Les couvertures de
dossier sont revalidées à chaque affichage (réponse `304` si rien n'a changé). Les scripts et
styles de l'interface sont versionnés de la même façon, ce qui évite qu'un navigateur garde
l'interface d'une ancienne version de Pellicule.

## Raccourcis clavier

| Touche | Action |
|---|---|
| `/` | rechercher (dans la galerie) |
| `q` | retirer le voile (mode confidentiel) |
| ← / → | photo précédente / suivante — en vidéo : ±10 s (Maj : ±60 s) |
| PgPréc / PgSuiv, `p` / `n` | média précédent / suivant |
| Espace, `k` | lecture / pause |
| `f` | plein écran |
| `m` | couper le son |
| `s` | sous-titres |
| `l` | réglages de luminosité / gamma |
| Échap | fermer |

## Notes

- Les fichiers et dossiers cachés (`.xxx`, `@eaDir`, `#recycle`…) sont ignorés.
- Sans `--password-hash`, la galerie est ouverte à quiconque atteint le port. Hors réseau local,
  servez-la en HTTPS (reverse proxy) : le mot de passe transite sinon en clair.
- Les liens symboliques sont suivis.

## Développement

```bash
cargo fmt --check
```

```bash
cargo clippy --all-targets -- -D warnings
```

```bash
cargo test
```

```bash
scripts/smoke.sh
```

`scripts/smoke.sh` lance le vrai binaire sur un dossier temporaire et vérifie les principales
routes HTTP, avec et sans mot de passe. La CI (`.github/workflows/ci.yml`) exécute ces étapes sur
`main` et les pull requests et vérifie que l'image Docker se construit. Publier une release
GitHub (`vX.Y.Z`) déclenche `.github/workflows/release.yml` : binaires statiques amd64/arm64
(avec somme SHA-256) attachés à la release, et image multi-plateforme poussée sur
`ghcr.io/arnaudhe/pellicule`.
