# ZplPrinter

Printer emulator for ZPL. It listens on a TCP port like a networked Zebra printer and renders incoming labels. Labels are drawn offline by the built-in [labelize](https://github.com/GOODBOY008/labelize) engine; the [Labelary](http://labelary.com/service.html) web service can be selected instead in settings. You can configure print density, label size and the TCP server.

[Releases](https://github.com/MrL0co/ZplPrinter/releases/latest)

## New in Version 3.0

The app has moved from Electron to [Tauri 2](https://v2.tauri.app). Installers are now a few MB instead of ~100 MB, and the app uses the operating system's web view.

Installers on the [Releases](https://github.com/MrL0co/ZplPrinter/releases/latest) page:

* Windows: NSIS setup (`.exe`) and MSI (`.msi`), for x64, x86 and arm64
* Linux: `.deb`, `.rpm` and `.AppImage`, for x64 and arm64
* macOS: universal `.dmg` and `.app` (Apple Silicon and Intel)

## Usage

Turn the printer on and send raw ZPL to the configured host and port (default `127.0.0.1:9100`), the same way you would send it to a networked Zebra printer:

```sh
printf '^XA^FO50,50^A0N,50^FDHello^FS^XZ' | nc 127.0.0.1 9100
```

Several labels in one job are split on `^XZ` and rendered one after another. Use the printer button in the toolbar to paste ZPL directly into the app. To accept jobs from other machines, set the host to `0.0.0.0` in settings.

### Renderers

* **Built-in (offline)** is the default. Labels are rendered on your machine in a few milliseconds, and nothing leaves your computer.
* **Labelary web service** sends each label to api.labelary.com. It needs internet access and is rate limited. Use it when you need output identical to Labelary's.

Both renderers can save labels as PNG or PDF.

## References
* [ZPL Command Support](http://labelary.com/docs.html)
* [labelize](https://github.com/GOODBOY008/labelize), the offline renderer
* [ZPL Web Service](http://labelary.com/service.html)
* [Tauri](https://v2.tauri.app)

## Release notes

### Version 3.0
* **Refactor** Moved from Electron to Tauri 2. TCP server, rendering and file saving now run in a Rust backend.
* **New** Redesigned UI with light and dark mode.
* **New** Offline rendering with the built-in labelize engine (default). Labelary is still available as an option in settings.
* **New** Test print: paste ZPL straight into the app.
* **Fix** Labels are saved to the chosen folder (before, they went to the working directory).
* **Fix** The printer keeps listening after the first job when "keep TCP connection open" is off. That option now only closes the client connection.
* **Fix** Labels split across several TCP packets are put back together before rendering.
* **Note** Settings from 2.x are not migrated. Set them again after upgrading.

### Version 2.0
* **Refactor** Reworked entire app to run in an Electron app instead of the Chrome Plugin API

### Version 1.6
* **Fix** PDF label export.
* **New** TCP input buffer size can be configure in settings.

### Version 1.5

* **New** Support to print multiple labels in one request.
* **New** Optional setting to keep tcp connection alive.

### Version 1.4.1

* **Fix** Minor fixes

### Version 1.4

* **New** Ability to save labels as image (PNG) or as PDF. (Thanks to [Derek Preston](https://plus.google.com/116997222122087717848/posts))

### Version 1.3

* **Change** Labelary web service call from GET to POST to support large ZPL templates. (Thanks to [pitufo](https://github.com/sbinkert/ZplPrinter/issues/1))

### Contributing

Prerequisites: Node.js, [Rust](https://rustup.rs) (current stable, which `src-tauri/rust-toolchain.toml` selects) and the [Tauri system dependencies](https://v2.tauri.app/start/prerequisites/) for your OS.

```sh
npm install
npm start        # run in development mode (tauri dev)
npm run make     # build installers for your OS (tauri build)
cd src-tauri && cargo test
```

Layout: `index.html` + `src/` is the frontend (TypeScript, Vite). `src-tauri/` is the Rust backend (`printer.rs` has the TCP server and both renderers, `config.rs` has the settings).
