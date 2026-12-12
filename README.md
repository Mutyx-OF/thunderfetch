# Turbofetch ⚡

A cross-platform download manager built on Rust and Tauri v2. It writes directly
into a preallocated file, steals work from slow connections, and scales HTTP/3
connections only while throughput rises.

```
turbofetch/
├── crates/
│   ├── engine/        headless async download engine (no UI code)
│   ├── cli/           `turbofetch` benchmark binary
│   └── native-host/   Chrome/Edge/Firefox native messaging host
├── src-tauri/         Tauri v2 desktop shell + IPC commands
├── src/               Svelte 5 + Tailwind UI
├── extension/         MV3 capture extension
└── scripts/           icon generator
```

## Why it is fast

1. **No merge pass.** The destination is `set_len`-ed once and every worker
   writes at its final offset with `write_at` / `seek_write`. There are no
   `.part` files to concatenate.
2. **Work stealing.** Fresh ranges come from an `AtomicU64` cursor. A worker
   that runs dry shrinks the slowest lease's `end` sentinel and takes the tail,
   so the slowest CDN edge never sets the finish time.
3. **Coalesced writes.** Incoming chunks accumulate in a 2 MiB `BytesMut` and
   flush through `spawn_blocking`, capped by a semaphore of 8 concurrent writes.
4. **Adaptive connections.** Four connections start; every 500 ms the engine
   compares throughput windows. It adds two connections while MB/s still rises
   and holds as soon as throughput plateaus (server rate limiting / bufferbloat).
5. **HTTP/3 + HTTP/2 + DNS striping.** rustls with the aws-lc-rs provider (hardware
   AES/SHA on x86_64 and Apple Silicon), hickory-resolver to spread ranges over
   several CDN edge IPs, automatic protocol fallback.
6. **Platform storage paths.** macOS uses `F_NOCACHE` and `F_PREALLOCATE`;
   Windows uses `FILE_FLAG_WRITE_THROUGH` and best-effort `SetFileValidData`.

## Build and run

Prerequisites: Rust 1.82+, Bun (for the UI), and the usual Tauri v2 platform
dependencies (Xcode command line tools on macOS, WebView2 on Windows).

```sh
bun install                 # UI dependencies
bun run build               # frontend into dist/
cargo build --release       # whole workspace
cargo test -p turbofetch-engine
```

Desktop app:

```sh
cargo install tauri-cli --version "^2" --locked   # once
cargo tauri dev
```

HTTP/3 is opt-in because reqwest still requires its unstable cfg:

```sh
RUSTFLAGS='--cfg reqwest_unstable' cargo build --release -p turbofetch-engine --features http3
```

Without the feature the same client negotiates HTTP/2 or HTTP/1.1.

### Benchmark against IDM

```sh
cargo run --release -p turbofetch-cli -- \
  https://releases.ubuntu.com/26.04/ubuntu-26.04-desktop-amd64.iso \
  --output ~/Downloads --connections 32
```

The CLI prints wall clock, average MB/s and live connection/ETA telemetry. Run it
on the same URL, at the same time of day, as IDM with the same connection count
to compare fairly. No throughput numbers are claimed here: measure on your link.

## Resume and crash safety

Completed byte ranges are coalesced and checkpointed to redb every 1.5 seconds.
On restart the engine loads the interval set, builds a queue from the *missing*
gaps only, reopens the preallocated file and continues. Pausing flushes the
pending checkpoint before the workers stop.

## Browser capture

The extension forwards URL, cookies, referer and user agent to the native host,
which writes a length-prefixed JSON frame to a Unix domain socket (macOS) or
named pipe (Windows). Turbofetch acknowledges only after the engine has started
the transfer, then the browser cancels its copy. See `extension/README.md`.

## Verification status

The UI builds and type-checks with Svelte 5. It shows only engine data; in a
plain browser (no Tauri host) it shows an empty state. The Rust workspace requires a Rust toolchain; the machine that
produced this tree had no `cargo`, so the workspace was **not compiled or tested
here**. Build it before relying on the throughput claims.

Known gaps:

- The telemetry ticker reports allocated RAM and a derived CPU estimate; it does
  not read process RSS or CPU time.
- The bandwidth limiter is a cooperative token bucket per engine; it paces
  writes, so a burst can still hit disk before the wait.
