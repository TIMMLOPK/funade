#!/bin/sh
# Installs the latest funade release to /usr/local/bin/funade.
# Set FUNADE_VERSION (e.g. v0.1.0) to pin a release.
set -eu

repo="TIMMLOPK/funade"
dest="/usr/local/bin/funade"

case "$(uname -s)" in
  Linux) os=linux ;;
  Darwin) os=darwin ;;
  *) echo "funade runs on Linux servers and on Linux or macOS machines that drive them" >&2; exit 1 ;;
esac

case "$(uname -m)" in
  x86_64 | amd64) arch=amd64 ;;
  aarch64 | arm64) arch=arm64 ;;
  *) echo "unsupported architecture: $(uname -m)" >&2; exit 1 ;;
esac

if [ -n "${FUNADE_VERSION:-}" ]; then
  base="https://github.com/$repo/releases/download/$FUNADE_VERSION"
else
  base="https://github.com/$repo/releases/latest/download"
fi

sudo=""
[ "$(id -u)" -eq 0 ] || sudo="sudo"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

asset="funade-$os-$arch"
curl -fsSL -o "$tmp/$asset" "$base/$asset"
curl -fsSL -o "$tmp/$asset.sha256" "$base/$asset.sha256"
if command -v sha256sum >/dev/null 2>&1; then
  (cd "$tmp" && sha256sum -c "$asset.sha256" >/dev/null)
else
  (cd "$tmp" && shasum -a 256 -c "$asset.sha256" >/dev/null)
fi

$sudo install -m 755 "$tmp/$asset" "$dest"
echo "installed $("$dest" --version 2>/dev/null || echo funade) to $dest"
if [ "$os" = linux ] && command -v systemctl >/dev/null 2>&1 && command -v docker >/dev/null 2>&1; then
  echo "next, on this server: sudo funade init <app>"
  echo "or, from your machine: funade init <app> --server <user@this-server>"
else
  echo "next, in your app's repository: funade init <app> --server <user@your-server>"
fi
