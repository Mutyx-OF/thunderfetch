# Turbofetch Capture

Intercepts browser downloads and hands them to the Turbofetch engine with the
session cookies, referer and user agent attached.

## Install the native host

1. Build the host:

   ```sh
   cargo build --release -p turbofetch-native-host
   ```

2. Copy the binary to a stable location and make the manifest point at it.
   Replace `REPLACE_WITH_ABSOLUTE_PATH` and `REPLACE_WITH_EXTENSION_ID`:

   - Chrome / Edge (macOS):
     `~/Library/Application Support/Google/Chrome/NativeMessagingHosts/app.turbofetch.host.json`
   - Chrome / Edge (Windows): registry key
     `HKCU\Software\Google\Chrome\NativeMessagingHosts\app.turbofetch.host`
     pointing at the manifest file.
   - Firefox (macOS): `~/Library/Application Support/Mozilla/NativeMessagingHosts/app.turbofetch.host.json`
     using the Firefox manifest in this folder.

3. Load the extension:

   - Chrome / Edge: `chrome://extensions` → Developer mode → Load unpacked →
     select this `extension/` folder. Copy the generated extension id into
     `allowed_origins` in the manifest, then re-register the host.
   - Firefox: `about:debugging` → This Firefox → Load Temporary Add-on →
     `manifest.json`.

## How capture works

The host process sends a length-prefixed JSON frame to
`~/Library/Application Support/Turbofetch/engine.sock` on macOS or
`\\.\pipe\turbofetch-engine` on Windows. Turbofetch replies
`{"accepted": true}` when it has queued the link. Nothing downloads until you
confirm the link in the app. For browser downloads the extension then cancels
its own copy, so bytes are never fetched twice.

Magnet links take the same path: the app reads the file list and opens the file
picker before it starts. If Turbofetch is closed, the host exits with a
diagnostic and the browser keeps the download.
