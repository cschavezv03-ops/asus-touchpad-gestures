#!/usr/bin/env bash
set -euo pipefail

usage() {
    cat <<'HELP'
Uso: ./uninstall.sh [--purge] [--help]

Detiene y deshabilita el servicio, y elimina la unidad y el binario.
Con --purge también elimina /etc/asus-touchpad-gestures.toml.
HELP
}

purge=false
for arg in "$@"; do
    case "$arg" in
        --purge) purge=true ;;
        --help|-h) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done

name=asus-touchpad-gestures
service="$name.service"
unit="/etc/systemd/system/$service"

if [[ -e "$unit" || -L "$unit" ]] ||
    systemctl is-active --quiet "$service" ||
    systemctl is-enabled --quiet "$service"; then
    sudo systemctl disable --now "$service"
fi
sudo rm -f -- "$unit" "/usr/local/bin/$name"
sudo systemctl daemon-reload

if "$purge"; then
    sudo rm -f -- "/etc/$name.toml"
fi
