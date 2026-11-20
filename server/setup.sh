#!/bin/sh
# Set up a server for Funade. Run as root, next to the funade binary:
#
#   sudo sh setup.sh ./funade-linux-amd64
#
# It needs Docker and git already installed. It is safe to run again.
set -eu

binary=${1:?usage: setup.sh <path to funade binary>}
proxy=/etc/funade/proxy
container=funade-caddy

command -v docker >/dev/null || { echo "install Docker first" >&2; exit 1; }
command -v git >/dev/null || { echo "install git first" >&2; exit 1; }

install -m 0755 "$binary" /usr/local/bin/funade

# The proxy: one Caddy that serves every app's live release.
mkdir -p "$proxy/sites"
[ -f "$proxy/Caddyfile" ] || echo 'import sites/*/Caddyfile' > "$proxy/Caddyfile"
if ! docker inspect "$container" >/dev/null 2>&1; then
    docker run -d --name "$container" --restart unless-stopped \
        -p 80:80 -p 443:443 -p 443:443/udp \
        -v "$proxy":/etc/caddy \
        -v funade-caddy-data:/data \
        caddy:2
fi

# The config is yours to write; see the README.
if [ ! -f /etc/funade/config.json ]; then
    echo "next: write /etc/funade/config.json, then: systemctl enable --now funade"
fi

here=$(dirname "$0")
install -m 0644 "$here/funade.service" /etc/systemd/system/funade.service
systemctl daemon-reload
[ -f /etc/funade/config.json ] && systemctl enable --now funade
echo "funade $(funade --version | cut -d' ' -f2) installed"
