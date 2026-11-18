# Unify native ADB transports

## Why

One macOS installer must reach physical USB devices and one explicitly selected emulator without a separate SDK build, ADB server, or privileged virtual USB driver.

## What Changes

Use the embedded ADB host for USB and raw IPv4 loopback, derive emulator-N as port N+1, retain the invocation target, and share authentication, bounded typed operations and QNX streams. Remove the diagnostic SDK feature and identify the backend offline as `direct`.

## Impact

The C ABI gains a closed immutable emulator attachment; a small socket BlockingConnection and owned reconnect loop reuse the existing AOSP transport. Windows and Linux retain their external backends. Real emulator coexistence, auth and physical USB remain separate acceptance gates.

