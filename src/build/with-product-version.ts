#!/usr/bin/env node
// Entry wrapper that supplies VOBOOST_PRODUCT_VERSION to the wrapped
// command. The product version is an explicit compile-time input owned by the
// release definition (release/version.toml → installer-version.env generated
// by the product build chain).
//
// Modes:
//   --dev                explicit local development label (0.0.0-dev) — never
//                        an implicit release fallback
//   --inputs <dir>       frozen inputs directory containing
//                        installer-version.env produced by the build chain
// The remaining arguments are the command to run with the variable set.
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

const SEMVER_RE =
    /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\+([0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*))?$/;

function fail(message: string): never {
    console.error(`with-product-version: ${message}`);
    process.exit(2);
}

const args = process.argv.slice(2);
let version: string | undefined;
if (args[0] === '--dev') {
    version = '0.0.0-dev';
    args.shift();
} else if (args[0] === '--inputs') {
    const inputsDir = args[1];
    if (inputsDir === undefined) fail('--inputs requires a directory');
    const envPath = join(inputsDir, 'installer-version.env');
    if (!existsSync(envPath)) fail(`frozen version input is missing: ${envPath}`);
    const match = /^VOBOOST_PRODUCT_VERSION=(\S+)\n?$/.exec(readFileSync(envPath, 'utf8'));
    if (match === null) fail(`malformed frozen version input: ${envPath}`);
    version = match[1];
    args.splice(0, 2);
}
if (version === undefined || !SEMVER_RE.test(version))
    fail(
        'VOBOOST_PRODUCT_VERSION must come from --dev or a frozen --inputs directory (canonical SemVer)'
    );
if (args.length === 0) fail('no command to wrap');

const result = spawnSync(args[0], args.slice(1), {
    stdio: 'inherit',
    env: { ...process.env, VOBOOST_PRODUCT_VERSION: version },
});
process.exit(result.status ?? 1);
