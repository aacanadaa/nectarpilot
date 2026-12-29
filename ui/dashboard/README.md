# NectarPilot Dashboard Preview (M0)

Static, dependency-free preview of the local control panel. Open `index.html` in a browser or serve it locally:

```powershell
python -m http.server 8787 --directory ui/dashboard
# then open http://127.0.0.1:8787/
```

Or from the repo root: `cargo run -p nectarpilot-cli -- dashboard-path`.

## What this is

- A visual sketch of the planned local dashboard: overview, gather profiles, planter timeline, relay policy, and safe defaults.
- Fully self-contained: no CDN fonts/scripts, no network requests, no telemetry, no game connection, no input injection.

## What this is not

- It is not a native desktop shell or a live macro UI yet. The Tauri/React (or Wails) shell, Rust backend IPC, and real capture/vision/input backends land in M1–M2.
- The "preview simulation" only updates numbers and a synthetic detection table in the browser.

## Design notes

- Dark, high-contrast panel with honey/mint/blue accents.
- Safety defaults are shown as first-class UI: dry-run, telemetry off, remote control off, LAN relay off, kill switch, input budgets.
- Colors and layout are original to NectarPilot; no third-party UI assets or fonts are bundled.
