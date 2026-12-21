#!/usr/bin/env bash
set -euo pipefail

usage() {
    cat <<'HELP'
Uso: ./install.sh [--help]

Compila como usuario normal (Cargo descarga dependencias si faltan). Usa sudo para instalar el binario y la
unidad de sistema, crear la configuración si falta e iniciar el servicio.
HELP
}

case "${1:-}" in
    --help|-h)
        usage
        exit 0
        ;;
esac
if (( $# != 0 )); then
    usage >&2
    exit 2
fi
if (( EUID == 0 )); then
    echo "Ejecuta install.sh como usuario normal, sin sudo." >&2
    exit 1
fi

cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
name=asus-touchpad-gestures
service="$name.service"
bin="/usr/local/bin/$name"
unit="/etc/systemd/system/$service"
config="/etc/$name.toml"

cargo build --release --locked --target-dir target
sudo install -D -m 0755 -- "target/release/$name" "$bin"
sudo install -D -m 0644 -- "packaging/$service" "$unit"
if [[ ! -e "$config" && ! -L "$config" ]]; then
    sudo cp --update=none -- packaging/config.toml "$config"
fi
if command -v restorecon >/dev/null 2>&1; then
    sudo restorecon -- "$bin" "$unit" "$config"
fi

sudo systemctl daemon-reload
# Type=exec confirma el exec antes de que el demonio lea la configuración.
if sudo systemctl enable "$service" &&
    sudo systemctl restart "$service" &&
    sleep 1 &&
    sudo systemctl is-active --quiet "$service"; then
    echo "Servicio activo: $service"
else
    echo "El servicio no arrancó correctamente. Últimas entradas del journal:" >&2
    sudo journalctl -u "$service" -n 50 --no-pager >&2 || true
    if ! sudo systemctl disable --now "$service"; then
        echo "Tampoco se pudo deshabilitar $service." >&2
    fi
    exit 1
fi
