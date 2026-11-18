import { describe, expect, it } from 'vitest';
import { packageCommands } from '../src/build/ci-package';

describe('secretless CI packaging', () => {
    const environment = { VOBOOST_PRODUCT_VERSION: '1.0.0-beta1' };
    for (const platform of ['windows', 'linux', 'macos'] as const) {
        it(`keeps the signed closure and role roots for ${platform}`, () => {
            const steps = packageCommands(
                platform,
                '/bundle',
                '/roots',
                '/output',
                '/work',
                environment
            );
            const packageStep = steps.find(
                (step) =>
                    step.arguments.includes('build-mac-dmg') ||
                    step.arguments.includes('build-executable')
            )!;
            expect(packageStep.arguments).toContain('/bundle/closure');
            expect(packageStep.arguments.join(' ')).not.toContain('corresponding-source');
            expect(packageStep.arguments).toContain('/roots/product.pem');
            for (const step of steps) {
                expect(step.environment.RELEASE_CATALOG_PUBLIC_KEY).toBe('/roots/product.pem');
                expect(step.environment.RESTORE_PUBLIC_KEY).toBe('/roots/restore.pem');
                expect(step.environment.NATIVE_EXECUTABLE_PUBLIC_KEY).toBe(
                    '/roots/native-executable.pem'
                );
                expect(step.environment.VOBOOST_OBSERVATION_DIRECTORY).toBe(
                    '/bundle/inputs/observation'
                );
                expect(step.environment.RUSTUP_TOOLCHAIN).toBe('1.98.0');
            }
            expect(JSON.stringify(steps)).not.toMatch(/sign-file|\.key\b|VOBOOST_TEST_ROLE_ROOTS/);
        });
    }
    it('builds the Linux CLI without desktop dependencies and verifies it before archiving', () => {
        const steps = packageCommands(
            'linux',
            '/bundle',
            '/roots',
            '/output',
            '/work',
            environment
        );
        const cargo = steps.find((step) => step.executable === 'cargo')!;
        expect(cargo.arguments).toEqual(
            expect.arrayContaining([
                '--locked',
                '--no-default-features',
                '--features',
                'cli',
                '--bin',
                'voboost-installer-cli',
            ])
        );
        expect(steps.some((step) => step.arguments.includes('node_modules/vite/bin/vite.js'))).toBe(
            false
        );
        const verify = steps.findIndex((step) => step.arguments.includes('--verify-package'));
        const archive = steps.findIndex((step) => step.arguments.includes('linux-tar-bzip2'));
        expect(verify).toBeGreaterThan(-1);
        expect(archive).toBeGreaterThan(verify);
    });
    it('checks each compiled role authority before Windows packaging', () => {
        const steps = packageCommands(
            'windows',
            '/bundle',
            '/roots',
            '/output',
            '/work',
            environment
        );
        const verify = steps.findIndex((step) =>
            step.arguments.includes('--verify-embedded-role-roots')
        );
        expect(steps[verify].arguments).toEqual([
            '--verify-embedded-role-roots',
            '/roots/product.fixture.sig',
            '/roots/restore.fixture.sig',
            '/roots/native-executable.fixture.sig',
        ]);
        expect(
            steps.findIndex((step) => step.arguments.includes('build-executable'))
        ).toBeGreaterThan(verify);
    });
    it('builds both thin macOS packages and verifies each DMG', () => {
        const steps = packageCommands(
            'macos',
            '/bundle',
            '/roots',
            '/output',
            '/work',
            environment
        );
        expect(steps[0].arguments[0]).toMatch(/build-macos-universal-app.sh$/);
        expect(steps[0].environment.VOBOOST_PRODUCT_MANIFEST_ROLE_FIXTURE_SIGNATURE).toBe(
            '/roots/product.fixture.sig'
        );
        expect(
            steps.filter((step) => step.executable === 'hdiutil').map((step) => step.arguments)
        ).toEqual([
            ['verify', '/output-arm64.dmg'],
            ['verify', '/output-x86_64.dmg'],
        ]);
        expect(steps.at(-1)).toMatchObject({
            executable: 'hdiutil',
            arguments: ['verify', '/output-x86_64.dmg'],
        });
    });
});
