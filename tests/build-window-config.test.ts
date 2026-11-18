import fs from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';

interface WindowConfig {
    label?: string;
    create?: boolean;
    url?: string;
    title?: string;
    width?: number;
    height?: number;
    minWidth?: number;
    minHeight?: number;
    maxWidth?: number;
    maxHeight?: number;
    center?: boolean;
    resizable?: boolean;
    fullscreen?: boolean;
    visible?: boolean;
    decorations?: boolean;
    transparent?: boolean;
    devtools?: boolean;
}

interface TauriConfig {
    productName: string;
    mainBinaryName: string;
    app: {
        windows: WindowConfig[];
        security: {
            csp: string;
        };
    };
    bundle: {
        active: boolean;
        targets: unknown[];
        windows?: unknown;
        linux?: unknown;
        macOS?: { bundleName?: string };
    };
}

interface CapabilityConfig {
    windows: string[];
    permissions: string[];
}

function readTauriConfig(): TauriConfig {
    return JSON.parse(
        fs.readFileSync(path.resolve('src-tauri/tauri.conf.json'), 'utf8')
    ) as TauriConfig;
}

function readDefaultCapability(): CapabilityConfig {
    return JSON.parse(
        fs.readFileSync(path.resolve('src-tauri/capabilities/default.json'), 'utf8')
    ) as CapabilityConfig;
}

describe('packaged GUI window', () => {
    it('defines one conditionally-created local main window', () => {
        const config = readTauriConfig();

        expect(config.app.windows).toEqual([
            {
                label: 'main',
                create: false,
                url: 'index.html',
                title: 'Voboost Installer',
                width: 1060,
                height: 740,
                minWidth: 900,
                minHeight: 640,
                center: true,
                resizable: true,
                fullscreen: false,
                visible: true,
                decorations: true,
                transparent: false,
                devtools: false,
            },
        ]);
        expect(config.app.security.csp).toMatch(/default-src 'self'/);
        expect(config.bundle.active).toBe(false);
        expect(config.bundle.targets).toEqual([]);
        expect(config.bundle).not.toHaveProperty('windows.nsis');
        expect(config.bundle).not.toHaveProperty('linux.appimage');
        expect(config.productName).toBe('Voboost Installer');
        expect(config.mainBinaryName).toBe('voboost-installer');
        expect(config.bundle.macOS?.bundleName).toBe('Voboost Installer');

        const cargoManifest = fs.readFileSync(path.resolve('src-tauri/Cargo.toml'), 'utf8');
        expect(cargoManifest).not.toMatch(/^tauri\s*=.*\bdevtools\b/m);

        const capability = readDefaultCapability();
        expect(capability.windows).toEqual(['main']);
        expect(capability.permissions).not.toContain('shell:default');
    });
});
