import crypto from 'node:crypto';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
    materializeCiRoleTrustProvision,
    materializeTestRoleTrustProvision,
    ROLE_TRUST_ROOTS,
    validateRoleTrustProvision,
    verifyPackagedRoleTrustRoots,
} from '../src/build/role-trust-roots.ts';

const temporaryDirectories: string[] = [];

function createTestProvision() {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'voboost-role-roots-test-'));
    temporaryDirectories.push(root);
    return materializeTestRoleTrustProvision(path.join(root, 'keys'), path.join(root, 'role.env'));
}

afterEach(() => {
    for (const directory of temporaryDirectories.splice(0)) {
        fs.rmSync(directory, { recursive: true, force: true });
    }
});

describe('role trust root provisioning', () => {
    it('documents the exact five Ed25519 role inputs without legacy roots', () => {
        const example = fs.readFileSync('config/.env.example', 'utf8');

        for (const definition of ROLE_TRUST_ROOTS) {
            expect(example).toContain(`${definition.pathEnvironment}=`);
            expect(example).toContain(`${definition.signaturePathEnvironment}=`);
        }
        expect(example).not.toMatch(/INSTALL_DESCRIPTOR|UNINSTALL_APPENDED|SELINUX_PATCHER/u);
    });

    it('keeps the dot-sourced test environment under a validated shell-safe temp root', () => {
        const wrapper = fs.readFileSync('scripts/cargo-test-with-ephemeral-role-roots.sh', 'utf8');

        expect(wrapper).toContain('getconf DARWIN_USER_TEMP_DIR');
        expect(wrapper).toContain('*[!A-Za-z0-9_./-]*');
        expect(wrapper).toContain('test -d "$temp_root"');
        expect(wrapper).toContain('${temp_root%/}/voboost-role-test.XXXXXX');
        expect(wrapper).toContain('TMPDIR=$role_root_tmp/compiler-tmp');
        expect(wrapper).toContain('. "$role_root_tmp/env"');
    });

    it('rejects hostile TMPDIR text without evaluating it', () => {
        const root = fs.mkdtempSync(path.join(os.tmpdir(), 'voboost-wrapper-hostile-'));
        temporaryDirectories.push(root);
        const marker = path.join(root, 'injected');
        const result = spawnSync('scripts/cargo-test-with-ephemeral-role-roots.sh', ['--help'], {
            cwd: process.cwd(),
            env: { ...process.env, TMPDIR: `${root};touch ${marker}` },
            encoding: 'utf8',
        });

        expect(result.status).toBe(2);
        expect(result.stderr).toContain('test temp root contains unsafe shell characters');
        expect(fs.existsSync(marker)).toBe(false);
    });

    it('accepts five distinct Ed25519 product roots and role-bound signatures', () => {
        const provision = createTestProvision();

        expect(
            validateRoleTrustProvision(provision.buildEnvironment).roots.map((root) => root.role)
        ).toEqual(ROLE_TRUST_ROOTS.map((definition) => definition.role));
    });

    it('rejects missing, equal, malformed, symlinked, and cross-role inputs', () => {
        const provision = createTestProvision();
        const missing = { ...provision.buildEnvironment };
        delete missing.RELEASE_CATALOG_PUBLIC_KEY;
        expect(() => validateRoleTrustProvision(missing)).toThrow(/RELEASE_CATALOG_PUBLIC_KEY/);

        const equal = { ...provision.buildEnvironment };
        equal.RESTORE_PUBLIC_KEY = equal.RELEASE_CATALOG_PUBLIC_KEY;
        equal.RESTORE_ROLE_FIXTURE_SIGNATURE = equal.RELEASE_CATALOG_ROLE_FIXTURE_SIGNATURE;
        expect(() => validateRoleTrustProvision(equal)).toThrow(/public keys must be distinct/);

        fs.writeFileSync(provision.roots[2].publicKeyPath, 'not a key');
        expect(() => validateRoleTrustProvision(provision.buildEnvironment)).toThrow(
            /valid public-key SPKI/
        );

        const repaired = createTestProvision();
        const symlink = path.join(path.dirname(repaired.roots[0].publicKeyPath), 'linked.pem');
        fs.symlinkSync(repaired.roots[0].publicKeyPath, symlink);
        const symlinked = { ...repaired.buildEnvironment, RELEASE_CATALOG_PUBLIC_KEY: symlink };
        expect(() => validateRoleTrustProvision(symlinked)).toThrow(/non-symlink regular file/);

        const crossed = { ...repaired.buildEnvironment };
        crossed.RELEASE_CATALOG_ROLE_FIXTURE_SIGNATURE = crossed.RESTORE_ROLE_FIXTURE_SIGNATURE;
        expect(() => validateRoleTrustProvision(crossed)).toThrow(/does not match its public key/);
    });

    it('materializes canonical CI PEM and exact fixture signature files from public inputs', () => {
        const source = createTestProvision();
        const root = fs.mkdtempSync(path.join(os.tmpdir(), 'voboost-role-ci-test-'));
        temporaryDirectories.push(root);
        const environment: NodeJS.ProcessEnv = {};
        for (let index = 0; index < ROLE_TRUST_ROOTS.length; index += 1) {
            const definition = ROLE_TRUST_ROOTS[index];
            const der = source.roots[index].publicKey.export({ format: 'der', type: 'spki' });
            environment[definition.publicDerEnvironment] = der.toString('base64');
            environment[definition.signatureEnvironment] = fs
                .readFileSync(source.roots[index].signaturePath)
                .toString('base64');
        }
        const githubEnvironmentPath = path.join(root, 'github-env');
        fs.writeFileSync(githubEnvironmentPath, 'EXISTING=value\n');

        const materialized = materializeCiRoleTrustProvision(
            path.join(root, 'keys'),
            githubEnvironmentPath,
            environment
        );

        expect(materialized.roots).toHaveLength(3);
        expect(fs.readFileSync(githubEnvironmentPath, 'utf8')).not.toContain(
            'AGENT_CATALOG_PUBLIC_KEY='
        );
        expect(fs.readFileSync(githubEnvironmentPath, 'utf8')).not.toContain(
            'NATIVE_MANIFEST_PUBLIC_KEY='
        );
        expect(fs.readFileSync(materialized.roots[0].publicKeyPath, 'utf8')).toMatch(
            /^-----BEGIN PUBLIC KEY-----/
        );
    });

    it('invokes the packaged executable with its three document-role fixtures', () => {
        const provision = createTestProvision();
        const runCommand = vi.fn();

        verifyPackagedRoleTrustRoots('/absolute/voboost-installer', provision, runCommand);

        expect(runCommand).toHaveBeenCalledWith('/absolute/voboost-installer', [
            '--verify-embedded-role-roots',
            provision.roots.find((root) => root.role === 'release-catalog')!.signaturePath,
            provision.roots.find((root) => root.role === 'restore')!.signaturePath,
            provision.roots.find((root) => root.role === 'native-executable')!.signaturePath,
        ]);
    });

    it('rejects non-Ed25519 CI public material before writing a usable provision', () => {
        const root = fs.mkdtempSync(path.join(os.tmpdir(), 'voboost-role-invalid-ci-test-'));
        temporaryDirectories.push(root);
        const environment: NodeJS.ProcessEnv = {};
        const rsa = crypto.generateKeyPairSync('rsa', { modulusLength: 2048 }).publicKey;
        for (const definition of ROLE_TRUST_ROOTS) {
            environment[definition.publicDerEnvironment] = rsa
                .export({ format: 'der', type: 'spki' })
                .toString('base64');
            environment[definition.signatureEnvironment] = Buffer.alloc(64).toString('base64');
        }
        const githubEnvironmentPath = path.join(root, 'github-env');
        fs.writeFileSync(githubEnvironmentPath, '');

        expect(() =>
            materializeCiRoleTrustProvision(
                path.join(root, 'keys'),
                githubEnvironmentPath,
                environment
            )
        ).toThrow(/SPKI algorithm must be Ed25519/);
    });
});
