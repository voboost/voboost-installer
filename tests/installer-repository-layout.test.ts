import fs from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';

const root = path.resolve(import.meta.dirname, '..');
const workflow = fs.readFileSync(path.join(root, '.github/workflows/build.yml'), 'utf8');
const offlinePackage = fs.readFileSync(path.join(root, 'src/build/offline-package.ts'), 'utf8');
const universalBuild = fs.readFileSync(
    path.join(root, 'scripts/build-macos-universal-app.sh'),
    'utf8'
);
const deviceVerifier = fs.readFileSync(path.join(root, 'scripts/verify-install.sh'), 'utf8');
const packageDocument = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8')) as {
    version: string;
    scripts: Record<string, string>;
};
const tauriDocument = JSON.parse(
    fs.readFileSync(path.join(root, 'src-tauri/tauri.conf.json'), 'utf8')
) as { version: string };
const cargoManifest = fs.readFileSync(path.join(root, 'src-tauri/Cargo.toml'), 'utf8');

describe('installer repository ownership', () => {
    it('binds every installer identity surface to the beta1 product release', () => {
        const cargoVersion = /^version = "([^"]+)"$/mu.exec(cargoManifest)?.[1];
        expect(packageDocument.version).toBe('1.0.0-beta1');
        expect(tauriDocument.version).toBe(packageDocument.version);
        expect(cargoVersion).toBe(packageDocument.version);
    });

    it('passes all seven DMG inputs through the direct macOS package entrypoint', () => {
        const script = packageDocument.scripts['package:macos'];
        expect(script).toContain('with-product-version.ts --inputs build/package-inputs');
        const arguments_ = script
            .split(' build-mac-dmg ')[1]
            ?.match(/"[^"\n]*"|[^\s]+/gu)
            ?.map((value) => value.replace(/^"|"$/gu, ''));
        expect(arguments_).toEqual([
            'build/universal/Voboost Installer.app',
            'build/package-closure',
            'roots/product.pem',
            'roots/product.fixture.sig',
            'roots/restore.fixture.sig',
            'roots/native-executable.fixture.sig',
            `build/packages/voboost-installer-${packageDocument.version}.dmg`,
        ]);
    });

    it('contains only current package entrypoints', () => {
        expect(fs.readdirSync(path.join(root, '.github/workflows')).sort()).toEqual(['build.yml']);
        expect(fs.readdirSync(path.join(root, 'src/build')).sort()).toEqual([
            'build-resources.ts',
            'build-test-resources.ts',
            'ci-package.ts',
            'lib-process.ts',
            'lib-project.ts',
            'lib-resources.ts',
            'license-provenance.json',
            'mac-rust-notices.test.ts',
            'mac-rust-notices.ts',
            'observation-helper.ts',
            'observation-sdk.ts',
            'offline-package.ts',
            'packaged-cli-contract.test.ts',
            'packaged-cli-contract.ts',
            'readable-licenses.test.ts',
            'readable-licenses.ts',
            'role-trust-roots.ts',
            'run-build-resources.ts',
            'source-inputs.ts',
            'with-product-version.ts',
        ]);
        for (const retired of [
            'config/install.schema.json',
            'config/update-channels.json',
            'releases',
            'scripts/publish-ota-manifest.sh',
            'scripts/publish-release.sh',
            'src-tauri/src/commands/install.rs',
        ]) {
            expect(fs.existsSync(path.join(root, retired)), retired).toBe(false);
        }
        expect(fs.statSync(path.join(root, 'scripts/verify-linux-cli.sh')).mode & 0o111).not.toBe(
            0
        );
    });

    it('ordinary workflow verifies source without release coordination or publication', () => {
        for (const required of [
            'npm run format:check',
            'npm run lint:check',
            'npm run typecheck',
            'npm test -- --run',
            'npm run test:coverage',
            'npm run test:rust',
            'npm run lint:rust',
            'npm run lint:openspec',
        ]) {
            expect(workflow).toContain(required);
        }
        expect(workflow).not.toMatch(
            /dev-vithar|release-request|release-event|contents: write|git push|gh release|upload-artifact/iu
        );
    });

    it('uses only beta1 ad-hoc macOS signing and no desktop publisher signing path', () => {
        expect(offlinePackage).toContain(
            "run('codesign', ['--force', '--options', 'runtime', '--sign', '-', application])"
        );
        expect(`${offlinePackage}\n${workflow}`).not.toMatch(
            /Developer ID|APPLE_SIGNING_IDENTITY|signtool|Authenticode|gpg|rpmsign|rpmkeys|\.asc|SIGNING_SECRET/iu
        );
    });

    it('builds both pinned thin targets and verifies one lipo application with exact roots', () => {
        expect(universalBuild).toContain(
            'targets="aarch64-apple-darwin:arm64 x86_64-apple-darwin:x86_64"'
        );
        expect(universalBuild).toContain('for pair in $targets');
        expect(universalBuild).toContain('lipo -create');
        expect(universalBuild).toContain('--verify-embedded-role-roots');
        for (const role of [
            'VOBOOST_PRODUCT_MANIFEST_PUBLIC_KEY_PEM',
            'VOBOOST_RESTORE_PUBLIC_KEY_PEM',
            'VOBOOST_NATIVE_EXECUTABLE_PUBLIC_KEY_PEM',
        ]) {
            expect(universalBuild).toContain(role);
        }
        expect(universalBuild).not.toMatch(/adb_arm|adb_x86/u);
        expect(universalBuild).toContain('npm !== tauri || npm !== cargo');
        expect(universalBuild).toContain(
            'plutil -insert VoboostReleaseIdentity -string "$release_identity"'
        );
        expect(universalBuild).not.toContain(
            'plutil -insert CFBundleShortVersionString -string 1.0.0'
        );
    });

    it('observes the installed flat product closure instead of legacy payload paths', () => {
        for (const current of [
            'agent-common.dex',
            'libimplant-arm64-v8a.so',
            'libimplant-armeabi-v7a.so',
            'voboost.json',
            'voboost.json.sig',
        ]) {
            expect(deviceVerifier).toContain(current);
        }
        expect(deviceVerifier).not.toMatch(
            /agents\.dex|payload\/arm64-v8a|payload\/armeabi-v7a|voboost-inject\.json/u
        );
    });
});
