---
name: skill-commands
description: "Runs voboost-installer build, test, and OpenSpec commands. Use when executing npm or cargo targets in voboost-installer; not for writing code or docs."
---

# Commands

- `npm run typecheck`: TypeScript gate.
- `npm run lint:check` / `npm run format:check`: read-only ESLint and Prettier gates.
- `npm run lint` / `npm run format`: modifying ESLint and Prettier commands.
- `npm test -- --run`: frontend tests once.
- `npm run test:build`: focused TypeScript resource and offline-package tests.
- `npm run test:ui`: focused GUI routing and operation tests.
- `npm run test:coverage`: full Vitest coverage gate.
- `npm run build`: type-check and build the Vite frontend.
- `npm run tauri:prepare`: build the frontend and stage platform-specific ADB resources once.
- `npx tauri build --no-bundle`: CI compile build; Tauri runs `tauri:prepare` through its build hook.
- `npm run package:macos -- <arguments>`: run the offline macOS package constructor over already-built signed product inputs.
- `npm run test:rust`: release-profile desktop Rust tests with disposable role roots.
- `npm run lint:rust`: release-profile desktop Rust Clippy with warnings denied and disposable role roots.
- `scripts/cargo-test-with-ephemeral-role-roots.sh --locked --no-default-features --features cli --bin voboost-installer-cli`: CLI-only Rust tests.
- `npm run lint:openspec`: strict OpenSpec gate plus repository evidence and language tests, via the lockfile-pinned CLI.
