# Fixed-leaf passive absence

## Why

A clean A9 device denies metadata for unrelated children of `/data`, so parent-wide listing cannot prove the absence of the product root. The passive observer needs to distinguish a missing fixed leaf from a denied lookup without inspecting unrelated entries.

## What Changes

Use a fixed-leaf no-follow stat ENOENT witness under unchanged verified parent metadata. Preserve passive operation, finite diagnostics, file identity/read bounds and actual state enumeration. Unknown diagnostics remain unavailable; no guest preparation or policy change is introduced. Retain actual A9 read-only tool results and explicitly leave rebuilt-observer and A11 runtime acceptance unverified.
