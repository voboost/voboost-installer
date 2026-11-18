# Inheritance

@../voboost-codestyle/AGENTS.md

- Use the product glossary: [English](../voboost/GLOSSARY.md) and [Russian](../voboost/GLOSSARY.ru.md). OpenSpec itself remains English-only.

# Skills

- Commands: [.ai/skill-commands/SKILL.md](.ai/skill-commands/SKILL.md)
- Security: [.ai/skill-security/SKILL.md](.ai/skill-security/SKILL.md)

# Architecture

- `src/` is the React 18/TypeScript frontend; `src-tauri/` is the Rust/Tauri 2 backend; `src/build/` owns packaging orchestration.
- Node 24.13.0 executes the flat TypeScript packaging entrypoints under `src/build/`; they are not frontend runtime code.
- `config/config-ts.json` references separate frontend and Node configs so DOM and Node globals never share one compilation.
- Frontend code displays the embedded release identity and selects only closed typed operations. Only the Rust backend may resolve ADB executables, packaged artifacts, fixed device paths, permissions, and scripts.
- Tauri commands return `Result<T, String>`; TypeScript calls them through `invoke()`.

# Frontend

- Use Fluent UI React, Zustand for global state, and React state for local state.
- Components use `ComponentName/ComponentName.tsx`, `.css`, and `index.ts`. Keep plain co-located BEM CSS; no Tailwind or CSS-in-JS.
- Keep UI copy and aligned locales in `src/i18n/{en,ru}.json`; English is the default.

# Source and Generated Artifacts

- `src-tauri/resources/adb/` contains source ADB resources; `src/build/build-resources.ts` owns `src-tauri/resources-staged/`.
- `dist/`, `src-tauri/target/`, generated Tauri schemas, and `build/` installer packages are outputs; never hand-edit them.
- Product closure bytes and signatures are external immutable package inputs from `voboost`; installer builds must verify them and must not author or change them.

# Evidence Gates

- `npm run test:coverage` enforces the frontend and packaging thresholds without replacing the named behavioral gates.
- A successful frontend or host build does not prove bundled ADB execution, root provisioning, daemon startup, emulator, or vehicle behavior.
- Product signing, release coordination, and publication belong to `voboost`; this repository owns only verification and packaging implementation.
- Report which OS bundles and physical gates ran; never infer cross-platform or in-car readiness from one host.
