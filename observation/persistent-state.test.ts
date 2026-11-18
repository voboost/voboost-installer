import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync, writeFileSync, mkdtempSync, mkdirSync, chmodSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";
import { persistentVehicleArmed } from '../../voboost/tools/emulator/functional-observations.ts';
const authority = { boot: "11111111-1111-1111-1111-111111111111", generationId: "11".repeat(32), catalogSha256: "22".repeat(32) };
const fixture = () => ({ schemaVersion: 1, releaseIdentity: "1.0.0-beta1", manifestSha256: "33".repeat(32), startupMode: "interface", killed: false, injections: [], executors: [], state: "ready", panic: false, generationId: authority.generationId, catalogSha256: authority.catalogSha256, persistentVehicleState: { bootId: authority.boot, observedAtBootMs: 99000, forcedEv: { outcome: "value", value: true }, pedestrianWarning: { outcome: "value", value: false } } });
test('packaged diagnostic retains status before uptime', () => {
 const source = readFileSync(new URL("../src-tauri/src/device_core.rs", import.meta.url), "utf8");
 const lines = source.split("\n");
 const start = lines.findIndex((line) => line.includes("printf 'persistent-vehicle-state-snapshot:"));
 const end = lines.findIndex((line, index) => index > start && line.includes("printf 'block-protection:"));
 assert.ok(start >= 0 && end > start);
 const script = lines.slice(start, end).map((line) => JSON.parse(line.trim().replace(/,$/, ""))).join("");
 const root = mkdtempSync(join(dirname(fileURLToPath(import.meta.url)), "diagnostic-order-"));
 try {
  const bin = join(root, "bin"), state = join(root, "public"), boot = join(root, "boot-id"), uptime = join(root, "uptime");
  mkdirSync(bin); mkdirSync(state);
  const value = fixture(); value.persistentVehicleState.observedAtBootMs = 100050;
  const status = join(state, "status.json"); writeFileSync(status, JSON.stringify(value) + "\n"); chmodSync(status, 0o644);
  writeFileSync(boot, authority.boot + "\n"); writeFileSync(uptime, "100.00 50.00\n");
  writeFileSync(join(bin, "head"), `#!/bin/sh\nif test "$3" = '${status}'; then printf '100.10 50.00\\n' > '${uptime}'; fi\nexec /usr/bin/head "$@"\n`); chmodSync(join(bin, "head"), 0o755);
  // Map GNU stat syntax to real host metadata; do not fabricate ownership or mode.
  writeFileSync(join(bin, "stat"), `#!${process.execPath}\nconst fs=require('node:fs');const s=fs.statSync(process.argv[4]);console.log(process.argv[3]==='%s'?s.size:s.uid+':'+(s.mode&511).toString(8)+':'+s.nlink);\n`); chmodSync(join(bin, "stat"), 0o755);
  const mapped = script.replaceAll("/data/voboost", state).replaceAll("/proc/sys/kernel/random/boot_id", boot).replaceAll("/proc/uptime", uptime).replaceAll("'0:644:1'", `'${process.getuid!()}:644:1'`);
  const run = spawnSync("sh", ["-c", mapped], { encoding: "utf8", env: { ...process.env, PATH: bin + ":" + process.env.PATH } });
  assert.equal(run.status, 0, run.stderr);
  assert.match(run.stdout, /current-boot-uptime=100.10/);
  assert.equal(persistentVehicleArmed(run.stdout + "block-protection:\n", authority).fev.status, "present");
 } finally { rmSync(root, { recursive: true }); }
});
