# bsmumbai (Rust)

Cross-platform Rust rewrite of [`bs-mumbai-downloader`](https://github.com/nav-shubham/bs-mumbai-downloader). Downloads **Business Standard**, **The Indian Express**, **Live Mint**, **The Economic Times**, **Financial Express** (Mumbai editions), and **The Hindu** (Delhi edition) PDFs from Telegram channels using a custom parallel `upload.getFile` downloader, with automatic fallback to `dailyepaper.in`.

## Features
- **Same CLI & config as Python**: papers `bs, ie, mint, hindu, et, fe`, aliases, flags (`-p/--paper`, `--date`, `-o/--open`, `--open-latest`, `--force`, `--limit`, `--list`, `--config`, `--no-fallback`, `-v/--verbose`, `--version`), `config.toml` keys, and env vars (`TELEGRAM_API_ID`/`TG_API_ID`, `TELEGRAM_API_HASH`/`TG_API_HASH`).
- **Executable-relative paths**: locates `config.toml`, `.env`, and `session/` relative to the executable (or two levels up when running from `dist/<os>/` or `target/<profile>/`), never the current working directory. `--config` overrides.
- **Custom parallel downloader**: opens N independent `SenderPool`s sharing the authorized session DC keys (default `connections = 8`, max `20`), fetches 512 KiB chunks via `upload.getFile`, writes at offsets into a preallocated `.tmp` file, handles `FLOOD_WAIT`, retries, `FILE_MIGRATE`, and `FILE_REFERENCE_*` refresh, cleans up `.tmp` on error or Ctrl+C, and falls back to single-connection `upload.getFile` on failure.
- **Numeric channel resolution**: resolves usernames directly; strips `-100` from numeric IDs (e.g. `-1004418408088`) and matches them in account dialogs.
- **Pure-Rust fallback**: ports `dailyepaper.in` scraping and Google Drive download logic (`bs, mint, hindu, et, fe`; skips `ie`) using `reqwest` (`rustls`) + `scraper`.
- **Per-OS binaries**: GitHub Actions tests and builds `ubuntu-22.04` (glibc compatible) and `windows-latest` release assets. `update.sh` installs into `dist/linux/` and `update.ps1` into `dist/windows/` without overwriting each other.

## Setup
1. Copy `.env.example` to `.env` (or set credentials in `config.toml`).
2. Copy `config.example.toml` to `config.toml`. To share the Python tool's downloads on both Windows and Linux:
   ```toml
   [download]
   target_folder = "../bs-mumbai-downloader/downloads"
   connections = 8
   ```
3. Fetch the binary for your OS:
   - Linux: `./update.sh`
   - Windows: `./update.ps1`
4. Run `bsmumbai` once interactively to sign in to Telegram (phone, login code, optional 2FA password). The session is saved in `session/`.

## Local Checks (no heavy build)
```bash
cargo fmt --check
taplo check Cargo.toml
shellcheck update.sh
actionlint .github/workflows/ci.yml
```
Full tests and release builds run on GitHub Actions (`.github/workflows/ci.yml`).
