import fs from 'node:fs';
import { describe, expect, it } from 'vitest';

const packageJson = JSON.parse(
    fs.readFileSync(new URL('../package.json', import.meta.url), 'utf8')
) as { scripts: Record<string, string> };
const wrapper = fs.readFileSync(
    new URL('../scripts/cargo-test-with-ephemeral-role-roots.sh', import.meta.url),
    'utf8'
);
const buildWorkflow = fs.readFileSync(
    new URL('../.github/workflows/build.yml', import.meta.url),
    'utf8'
);

describe('installer Rust release profile', () => {
    it('uses one release profile for development, tests, Clippy, CI, and packages', () => {
        expect(packageJson.scripts['tauri:dev']).toBe(
            'node src/build/with-product-version.ts --dev tauri dev --release'
        );
        expect(wrapper).toContain(
            'cargo "$cargo_command" --release --manifest-path "$cargo_manifest" "$@"'
        );

        expect(packageJson.scripts['test:rust']).toContain(
            'cargo-test-with-ephemeral-role-roots.sh'
        );
        expect(packageJson.scripts['lint:rust']).toContain(
            'cargo-test-with-ephemeral-role-roots.sh'
        );
        expect(buildWorkflow).toContain('npm run test:rust');
        expect(buildWorkflow).toContain('npm run lint:rust');
        expect(buildWorkflow).not.toContain('--debug');
    });
});
