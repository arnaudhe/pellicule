# Pellicule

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
- **Réglages d'image** : luminosité, gamma, contraste, saturation (curseurs, mémorisés).
- **Liens opaques** : chaque fichier / dossier est désigné par un identifiant de 16 caractères
  (BLAKE3 à clé du chemin, encodé base64url), `2025/vacances/toto/IMG_01.jpg` devient un lien de la forme `/m/iVDX8VGFHhtXhXK8`.
  Les liens sont stables entre deux redémarrages ; avec `--secret`, ils ne sont pas devinables.

## Prérequis

- Rust ≥ 1.85 (édition 2024)
- `ffmpeg` et `ffprobe` dans le `PATH` (recommandé ; sans eux, seuls les formats natifs du
  navigateur sont lisibles et les vidéos n'ont pas de miniature)

## Utilisation

```bash
cargo build --release
```

```bash
./target/release/pellicule /chemin/vers/photos --ip 0.0.0.0 --port 8080 --title "Nos souvenirs" --secret "une phrase secrète"
```

| Option | Variable d'env. | Défaut | |
|---|---|---|---|
| `<ROOT>` | `PELLICULE_ROOT` | — | dossier racine |
| `-i, --ip` | `PELLICULE_IP` | `127.0.0.1` | adresse d'écoute |
| `-p, --port` | `PELLICULE_PORT` | `8080` | port d'écoute |
| `-t, --title` | `PELLICULE_TITLE` | `Pellicule` | titre affiché |
| `-s, --secret` | `PELLICULE_SECRET` | *(vide)* | clé des identifiants opaques |
| `--cache-dir` | `PELLICULE_CACHE` | `<tmp>/pellicule-cache` | cache des miniatures |
| `--no-cache` | | | désactive le cache disque |
| `--ffmpeg`, `--ffprobe` | `PELLICULE_FFMPEG`, `PELLICULE_FFPROBE` | `ffmpeg`, `ffprobe` | exécutables |

## Raccourcis clavier

| Touche | Action |
|---|---|
| `/` | rechercher (dans la galerie) |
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
- Aucune authentification : exposez le service derrière un reverse proxy authentifié si
  l'adresse d'écoute n'est pas locale.
- Les liens symboliques sont suivis.
