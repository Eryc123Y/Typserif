## Before you update

- The repository moved to [sudotea/Typserif](https://github.com/sudotea/Typserif) and the Docker image is now `ghcr.io/sudotea/typserif`. Change the image in `docker-compose.yml`; `ghcr.io/sirblobby/typserif` gets no new versions. See [moving to the sudotea image](https://sudotea.github.io/Typserif/self-hosting/updates-and-backups/#moving-to-the-sudotea-image).
- LaTeX is now off by default on new servers. Servers that already have LaTeX documents keep it on (bc32d74).
- The documentation moved to [sudotea.github.io/Typserif](https://sudotea.github.io/Typserif/).

## Additions

- Create documents from templates, and missing template thumbnails are filled in (95949e2)
- Insert drawings as SVG through the utils package (93e1514)
- A compile delay for the live preview in Site Settings or with `PREVIEW_COMPILE_DELAY_MS` (aff27fe)
- The server loads `.env` files (63e771b)
- Docker images for arm64 as well as amd64 (74ee9f4)

## Improvements

- Live previews of the same document share their compiles, so several people typing no longer slow each other down (aff27fe)
- The live preview reloads files only when a file or package is missing, and reuses files that have not changed (3964abe)
- Autosave skips documents that have not changed (3964abe)
- Template thumbnails render one at a time (287ea70)
- Drawings work by file name without an extra compile (0c56a97)

## Fixes

- Korean, Japanese and Chinese input works in Suggesting mode (a99ee89)
- The zoomed preview scrolls all the way to its left edge (040db8c)
- Drawing titles stay unique within a folder (32844e1)

**Full Changelog**: https://github.com/sudotea/Typserif/compare/2.5.1...2.5.2
