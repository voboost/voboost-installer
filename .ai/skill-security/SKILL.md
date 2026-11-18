---
name: skill-security
description: "Reviews and extends voboost-installer security boundaries. Covers closed operations, remote manifest verification, and install readiness. Use when changing trust, download, or install logic; not for UI styling or docs."
---

# Security

- Expose closed typed backend operations, not raw shell, ADB arguments, arbitrary local or remote paths, or scenario commands. Adding config data must not expand backend authority.
- Verify packaged `voboost.json` as a raw 64-byte Ed25519 signature over its exact bytes before parsing, then require its exact flat size/SHA-256 inventory.
- The installer has no product download, channel selection, arbitrary local manifest import, or mutable endpoint. Diagnostic log export remains a separate fixed operation.
- Install readiness requires the complete freshly built and verified product closure, platform package, and all declared signatures. Code state alone is not ready for installation or vehicle verification.
