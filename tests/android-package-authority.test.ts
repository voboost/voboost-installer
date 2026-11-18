import { chmodSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { describe, expect, it } from 'vitest';

const verifier = new URL('../scripts/verify-android-package-authority.sh', import.meta.url)
    .pathname;
const digest = 'ab'.repeat(32);

describe('Android package removal authority correlation', () => {
    it('accepts only one uninstaller authority equal to the verified APK signer', () => {
        const root = mkdtempSync(join(tmpdir(), 'voboost-android-authority-'));
        try {
            const apk = join(root, 'voboost.apk');
            const uninstaller = join(root, 'voboost-uninstall');
            const apksigner = join(root, 'apksigner');
            writeFileSync(apk, 'signed apk fixture');
            writeFileSync(
                apksigner,
                `#!/bin/sh\nprintf 'Signer #1 certificate SHA-256 digest: ${digest}\\n'\n`
            );
            chmodSync(apksigner, 0o700);
            const run = () =>
                spawnSync('bash', [verifier, apk, uninstaller, apksigner], {
                    encoding: 'utf8',
                });

            writeFileSync(uninstaller, `ELF\0VOBOOST-ANDROID-CERT-SHA256:${digest}\0signature`);
            expect(run().status).toBe(0);

            writeFileSync(
                uninstaller,
                `ELF\0VOBOOST-ANDROID-CERT-SHA256:${'cd'.repeat(32)}\0signature`
            );
            expect(run().stderr).toContain('does not match');

            writeFileSync(
                uninstaller,
                `VOBOOST-ANDROID-CERT-SHA256:${digest}\0VOBOOST-ANDROID-CERT-SHA256:${digest}`
            );
            expect(run().stderr).toContain('exactly one');

            writeFileSync(uninstaller, 'ELF\0VOBOOST-ANDROID-CERT-SHA256:not-a-digest');
            expect(run().stderr).toContain('exactly one');

            writeFileSync(uninstaller, `ELF\0VOBOOST-ANDROID-CERT-SHA256:${digest}`);
            writeFileSync(
                apksigner,
                `#!/bin/sh\nprintf 'Signer #1 certificate SHA-256 digest: ${digest}\\nSigner #2 certificate SHA-256 digest: ${digest}\\n'\n`
            );
            expect(run().stderr).toContain('exactly one current signer');
        } finally {
            rmSync(root, { recursive: true, force: true });
        }
    });
});
