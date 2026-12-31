#!/usr/bin/env bash
set -euo pipefail

# Download latest Linux binary from GitHub Releases into dist/linux/
# Never touches dist/windows/.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DIST_DIR="${SCRIPT_DIR}/dist/linux"
ASSET="bsmumbai-linux-x86_64"
REPO="${REPO:-nav-shubham/bs-mumbai-downloader-rs}"
TAG="${1:-latest}"

mkdir -p "${DIST_DIR}"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "${TMP_DIR}"' EXIT

if [[ "${TAG}" == "latest" ]]; then
    URL_BASE="https://github.com/${REPO}/releases/latest/download"
else
    URL_BASE="https://github.com/${REPO}/releases/download/${TAG}"
fi

echo "Downloading ${ASSET} from ${URL_BASE}..."
curl -fL --retry 3 -o "${TMP_DIR}/${ASSET}" "${URL_BASE}/${ASSET}"
curl -fL --retry 3 -o "${TMP_DIR}/${ASSET}.sha256" "${URL_BASE}/${ASSET}.sha256"

(cd "${TMP_DIR}" && sha256sum -c "${ASSET}.sha256")

install -m 0755 "${TMP_DIR}/${ASSET}" "${DIST_DIR}/bsmumbai"
echo "Installed: ${DIST_DIR}/bsmumbai"
