#!/usr/bin/env bash
set -euo pipefail

# Killa Kiwi VPS Installer & Linux UDP Kernel Tuner (Ubuntu 24.04 / Debian 12)
# Usage: sudo bash deploy-vps.sh <PUBLIC_VPS_IP>

PUBLIC_IP="${1:-$(curl -fsSL https://api.ipify.org || echo '127.0.0.1')}"
PORT="${2:-7777}"

echo "[1/5] Tuning Linux UDP socket buffers for 120fps QUIC SFU..."
cat >/etc/sysctl.d/99-killa-kiwi.conf <<'EOF'
net.core.rmem_max = 16777216
net.core.wmem_max = 16777216
net.core.rmem_default = 2097152
net.core.wmem_default = 2097152
net.core.netdev_max_backlog = 10000
net.ipv4.tcp_congestion_control = bbr
net.core.default_qdisc = fq
EOF
sysctl --system

echo "[2/5] Creating killa user & data dir..."
id -u killa >/dev/null 2>&1 || useradd --system --home /var/lib/killa-kiwi --shell /usr/sbin/nologin killa
mkdir -p /var/lib/killa-kiwi
chown -R killa:killa /var/lib/killa-kiwi

echo "[3/5] Installing killa-server binary..."
if [[ ! -f /usr/local/bin/killa-server ]]; then
  echo "Copy your compiled Linux killa-server binary to /usr/local/bin/killa-server first!"
  exit 1
fi
chmod +x /usr/local/bin/killa-server

echo "[4/5] Opening UDP port ${PORT}..."
if command -v ufw >/dev/null 2>&1; then
  ufw allow "${PORT}/udp"
fi

echo "[5/5] Installing & starting systemd service..."
sed "s/YOUR_VPS_IP/${PUBLIC_IP}/g; s/:7777/:${PORT}/g" "$(dirname "$0")/killa-server.service" > /etc/systemd/system/killa-server.service
systemctl daemon-reload
systemctl enable --now killa-server

sleep 2
journalctl -u killa-server -n 25 --no-pager
