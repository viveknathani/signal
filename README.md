# Signal

Signal is a native macOS network monitor built with Tauri, Rust, and React.

## Current Behavior

- Rust owns the runtime, collectors, reducer, state, and persistence.
- React renders the dashboard from `get_initial_state()` plus live Tauri events.
- A macOS menu bar tray is created at startup.
- The tray title shows live download and upload speeds for the selected interface.
- Left click on the tray opens and focuses the standard app window.
- The tray menu includes `Open Signal` and `Quit Signal`.
- Closing the dashboard hides it while monitoring continues in the menu bar.
- Release builds launch at login without opening the dashboard or adding a Dock icon.
- Use `Quit Signal` from the tray menu to stop the app completely.

## Traffic Light Rules

- `🟢` means download is meaningfully higher than upload.
- `🔵` means upload is meaningfully higher than download.
- `🟡` means traffic is roughly balanced or effectively idle.
- Idle traffic is treated as neutral when both rates are below `2 KB/s`.
- Balanced traffic is treated as neutral when the delta is within `15%` of the higher side.

## Dashboard Data

- Interface inventory is read from macOS APIs.
- Throughput is sampled from real interface counters.
- Connectivity probes track `Gateway`, `Dns`, and `Internet`.
- In-memory history is bounded to the last 10 minutes.
- SQLite keeps time-series samples and clears entries older than 2 days in the background.

## Development

- App icons are generated from the single source SVG at `src-tauri/icons/app-icon.svg`:

```bash
cargo tauri icon src-tauri/icons/app-icon.svg -o src-tauri/icons
```

- Start the frontend and Tauri shell:

```bash
cargo tauri dev
```

- Format the Rust backend:

```bash
cargo +nightly fmt --manifest-path src-tauri/Cargo.toml
```

- Type-check the frontend:

```bash
npm run build
```

- Check the Rust backend:

```bash
cargo check --manifest-path src-tauri/Cargo.toml
```
