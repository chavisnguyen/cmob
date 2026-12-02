# cmob — Cmux Mobile & Desktop Companion

[![release](https://img.shields.io/github/v/release/chavisnguyen/cmob)](https://github.com/chavisnguyen/cmob/releases)
[![PWA Live](https://img.shields.io/badge/PWA-Live%20on%20GitHub%20Pages-success)](https://chavisnguyen.github.io/cmob/)
[![license](https://img.shields.io/badge/license-MIT-blue)](./LICENSE)
[![Tailscale](https://img.shields.io/badge/Tailscale-Ready-1004a6)](https://tailscale.com/)

**Watch and control your AI coding agents and [cmux](https://cmux.com/) workspaces from your phone or desktop browser.**  
Built for **Claude Code**, **Antigravity (AGY)**, **Codex**, **Kiro**, and **OpenCode** — over private [Tailscale](https://tailscale.com/) HTTPS.

🌐 **Open App:** [chavisnguyen.github.io/cmob](https://chavisnguyen.github.io/cmob/) · 🎮 **Interactive Demo:** [Try without setup](https://chavisnguyen.github.io/cmob/?demo=1)

---

### Desktop Workspace (`≥1024px`)

![cmob desktop workspace UI](docs/images/desktop.png)

### Mobile PWA (`Workspaces · Chat · wterm Terminal · Quota & Codeburn`)

![cmob mobile UI](docs/images/mobile.png)

---

## What You Get

- **Adaptive Desktop & Mobile UI** — Full split-pane workspace IDE on desktop; touch-first navigation, iOS/Android lock-screen Web Push, and `#0A84FF` unread badges on mobile.
- **Orca-Style Agent Chat** — Streaming markdown & diffs, collapsible thinking/tool blocks, subagent status cards, queued prompts, image uploads, `+ Tab` launcher (model/effort), and tab fork.
- **Interactive Approvals & Wizards** — Answer multi-question TUI wizards, tool permissions, and startup dialogs directly from Chat.
- **Live Quota & Codeburn Spend** — Track 5h/weekly quota limits (`Claude Code`, `Codex`, `Antigravity`) and daily spend from the `Usage` tab or desktop top-bar pill.
- **Git Changes & File Viewer** — Inspect unified diffs, stage/unstage/discard changes (`Changes`), and view Markdown plans or source files inline.
- **`wterm` Live Terminal** — Hardware-accelerated terminal streaming (`cmux.render-grid.v1`) with touch scrolling and a sticky `Ctrl`/`Alt`/`Esc`/`Tab` bar.
- **Fast & Private** — Loopback Rust gateway (`127.0.0.1:8088`), pooled `cmux.sock` + `kqueue` streaming, direct APNs/FCM Web Push (no third-party relay), and revocable 256-bit per-device tokens.

---

## Quick Start

**Requirements:** Mac (Apple Silicon) running [cmux](https://cmux.com/) + [Tailscale](https://tailscale.com/).

```bash
# 1. Install (Homebrew)
brew tap chavisnguyen/cmob https://github.com/chavisnguyen/cmob
brew install cmob

# 2. Configure & pair (run inside a cmux terminal)
cmob setup            # Creates token, shell autostart, starts daemon
cmob qr --tailscale   # Prints single-use pairing QR & URL
```

- **Phone:** Open [chavisnguyen.github.io/cmob](https://chavisnguyen.github.io/cmob/) in Safari (iOS) or Chrome (Android), **Add to Home Screen** (required on iOS for Web Push), then scan the QR code.
- **Desktop:** Open the pairing URL in any browser (or `http://127.0.0.1:8088` locally on the same Mac). Run `cmob qr --tailscale` on additional Macs to switch hosts.

---

## CLI & Supported Agents

| Agent | CLI | Native Support |
|---|---|---|
| **Antigravity (AGY)** | `agy`, `agys` | Parallel tools, subagent/background cards, `ask_question` wizards, model picker, quota buckets |
| **Claude Code** | `claude` | Tool streams, `AskUserQuestion`, permission cards, model/effort, tab fork, 5h/7d quota & Codeburn |
| **Codex** | `codex` | Subagent rollout resolution, startup dialogs, patch diffs, model/effort controls, quota & Codeburn |
| **Kiro** | `kiro-cli`, `kiro` | Live PID/TTY discovery, structured confirmations, transcript tailing |
| **OpenCode** | `opencode` | SQLite session reader, `question` wizard cards, double-`Esc` interrupt, model flags |

| Command | Purpose |
|---|---|
| `cmob setup` / `uninstall` | First-time setup (autostart + daemon) or clean removal |
| `cmob qr [--tailscale]` | Print single-use pairing QR (`Tailscale HTTPS` or local loopback) |
| `cmob status` | Check gateway (`v0.3.11`), `cmux.sock`, Tailscale URL, and active clients |
| `cmob start` / `stop` / `restart` | Control the background daemon |
| `cmob devices [revoke <id>]` | List or revoke paired devices |
| `cmob logs [-f]` | View `~/.cmux/gateway.log` |

---

## Docs & Credits

- [Security Architecture](docs/security.md) · [Troubleshooting](docs/troubleshooting.md) · [Configuration](docs/configuration.md) · [Development](docs/development.md)
- Built for [cmux](https://github.com/manaflow-ai/cmux), inspired by [Orca](https://github.com/stablyai/orca) and [cmux-pocket](https://github.com/shiquda/cmux-pocket).
- License: [MIT](LICENSE) © 2026 Chavis Nguyen
