# Killa Kiwi VPS Deployment & Sizing Guide

## Recommended VPS Specs (6 Concurrent Participants)

| Scenario | Ingress | Egress | CPU | RAM |
| :--- | :--- | :--- | :--- | :--- |
| 1× 1080p/1440p 120fps @ 20 Mbps + 6× 510 kbps voice | ~23 Mbps | ~115 Mbps | < 0.5 vCPU | ~120 MB |
| 2× 120fps streams simultaneously @ 20 Mbps | ~43 Mbps | ~215 Mbps | ~0.7 vCPU | ~180 MB |
| All 6 streaming 120fps (with simulcast background tiles) | ~90 Mbps | ~180–250 Mbps | 1.0–1.5 vCPU | ~250 MB |

- **Minimum VPS:** 2 vCPU · 2 GB RAM · 40 GB NVMe · 1 Gbps port · ≥ 20 TB/mo (~$5–8/mo)
- **Recommended VPS:** 4 vCPU (AMD EPYC / Ryzen) · 4–8 GB RAM · 80–160 GB NVMe · 1 Gbps+ port · ≥ 20 TB/mo or unmetered (~$10–20/mo)
- **Good providers:** Hetzner Cloud, Netcup, OVH, BuyVM. **Avoid AWS/GCP/Azure** for egress-heavy video SFUs.

## Quick Deploy (Ubuntu 24.04 / Debian 12)

1. Upload the compiled Linux `killa-server` binary to `/usr/local/bin/killa-server`.
2. Run:
   ```bash
   sudo bash deploy/deploy-vps.sh <YOUR_VPS_IP> 7777
   ```
3. Copy the printed `killa://<VPS_IP>:7777/<token>#<cert_pin>` invite link and paste it into `killa-client`.
4. Share the exact same invite link with your 5 friends!

## Local Testing (Single PC)
Launch `killa-client.exe` and click **START LOCAL TEST SERVER & CONNECT (1-CLICK)**, then click **Invite** in the sidebar to copy the URL and launch a second `killa-client.exe --invite "<url>" --name "Friend"` window.
