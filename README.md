<div align="center">
  <img src="app-icon.png" alt="Task Manager" width="96" />
  <h1>Task Manager</h1>
  <p><strong>A system monitor for macOS</strong></p>
  <p>A fork of <a href="https://github.com/Abdenasser/neohtop">NeoHtop</a> (MIT), reworked for macOS and Apple Silicon.</p>
</div>

<p align="center"><b>English</b> · <a href="README.ru.md">Русский</a> · <a href="README.zh-CN.md">简体中文</a></p>

## Features

- **Who uses your resources.** CPU, memory, GPU and network broken down by app, agent and script, with a chart of the last few minutes.
- **Process card.** Open files and downloads, network connections, local model servers (Ollama, LM Studio, oMLX), pause and terminate.
- **Which model is loaded.** Name, size, quantization, architecture and context length, read from `config.json`, the model card, the safetensors index and the GGUF header.
- **Browser tabs.** Tabs of Chrome and other Chromium browsers, a per-tab measurement, and a button that opens the browser's own task manager.
- **Network without double counting.** Traffic of VPN and proxy apps (Happ, Clash, WireGuard and others) is shown apart from the apps whose traffic they carry.
- **Temperatures.** Every SMC sensor without admin rights: CPU, GPU, memory, SSD, battery, power.
- **Disk cleanup.** What takes up space, with the analysis kept between launches.
- **Menu bar overview.** Live readings at a glance; click a tile to open its details.

The interface is available in English, Russian and Simplified Chinese: by default it follows the macOS language, and you can change it in Settings → General → Language.

## Optional admin helper

macOS does not let a normal app see the files, CPU and memory of other users' processes (WindowServer, root services). In the settings you can install a small helper, `tm-helper`, that runs as a launchd service as root and **only reads**:

- the open files of one process (`lsof`), loopback connections and per-process counters (`proc_pidinfo`);
- it answers only the user who installed it (`getpeereid`) and accepts three fixed requests, with no shell;
- it never terminates, pauses or changes anything.

Installing and removing it goes through the macOS password dialog; the app never sees the password. Code: [`src-tauri/src/bin/tm-helper.rs`](src-tauri/src/bin/tm-helper.rs), [`src-tauri/src/helper.rs`](src-tauri/src/helper.rs).

## Build

You need Node.js 22, Rust 1.88+ and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/).

```bash
npm ci
npm run tauri build -- --bundles app
```

The app is written to `src-tauri/target/release/bundle/macos/Task Manager.app`. The build is not signed with an Apple Developer ID.

For development: `npm run tauri dev`; tests: `cargo test --manifest-path src-tauri/Cargo.toml`.

## Privacy

Data about your system stays on your computer. NeoHtop's anonymous usage statistics are compiled in only when `NEOHTOP_ANALYTICS_ENDPOINT` is set at build time; without it the app sends nothing.

## License and credits

MIT, see [LICENSE](LICENSE). Based on [NeoHtop](https://github.com/Abdenasser/neohtop) by Abdenasser Elidrissi and contributors; the original NeoHtop description is in [docs/NEOHTOP_README.md](docs/NEOHTOP_README.md).
