# Build RowQuill from source

[Documentation](../README.md) · [Testing](testing.md) · [Release checks](releasing.md)

**Proposed roadmap · 1.1–2.0** — [Feature specification](../superpowers/specs/2027-01-01-rowquill-1.1-to-2.0-design.md) · [Implementation plan](../superpowers/plans/2027-01-01-rowquill-1.1-to-2.0.md) (Vietnamese). These documents describe planned work.

## Prerequisites

Use Node.js 24 with npm, stable Rust and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your platform. Install the platform toolchain before building dependencies.

| Host | Desktop toolchain | Bundle |
| --- | --- | --- |
| Windows 11 x64 | Visual Studio C++ Build Tools with the Windows SDK, Rust `x86_64-pc-windows-msvc` and WebView2 | MSI |
| macOS 15 | Xcode Command Line Tools | `.app` |
| Ubuntu 24.04 x64 | WebKitGTK 4.1, GTK development libraries and a C/C++ build toolchain | `.deb` |

For the Ubuntu dependency list and exact CI runners, see [ci.yml](../../.github/workflows/ci.yml).

## Start the desktop app

Run from the repository root.

```sh
npm ci
npm run tauri dev
```

Tauri starts Vite on `127.0.0.1:1420`. The desktop process handles the database connections and native dialogs. Running `npm run dev` alone starts the frontend and is useful for browser tests with fixtures.

For a separate test workspace, quit other instances and set `ROWQUILL_ACCEPTANCE_WORKSPACE` to an existing, absolute path to an empty directory before launching Tauri. This changes the workspace location and bypasses the normal single-instance check. Use disposable connections. OS credential stores remain shared. Unset the variable after testing.

## Build a local package

```sh
npm run tauri build -- -- --locked
```

Look under `src-tauri/target/release/bundle/` or the equivalent location in `CARGO_TARGET_DIR`. A local build does not run the [release signing workflow](signing.md).

## Find the code

| Path | Responsibility |
| --- | --- |
| [src/app](../../src/app) | Shell, command palette, keymap, locale and workspace state |
| [src/features](../../src/features) | Editor, connections, table grid, results, plans and tools |
| [src/ipc](../../src/ipc) | Frontend interface to desktop commands |
| [src-tauri/src](../../src-tauri/src) | Drivers, SQL boundaries, sessions, credentials, schema tools and exports |
| [src-tauri/migrations](../../src-tauri/migrations) | Local workspace schema migrations |
| [tests/e2e](../../tests/e2e) and [src-tauri/tests](../../src-tauri/tests) | Browser workflows and Rust integration tests |
| [scripts](../../scripts) | Desktop smoke checks, packaging and benchmarks |

## Before opening a pull request

Describe the user-visible behavior and how to reproduce it. Add a focused regression test, run the [relevant checks](testing.md) and document any engine or platform you could not exercise. Include both themes when changing visual behavior. Use synthetic data in screenshots and test fixtures.
