import { existsSync, readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

describe('offline installer runtime surface', () => {
    it('does not expose catalog, local import, or download commands to the GUI', () => {
        const app = readFileSync(new URL('../src/App.tsx', import.meta.url), 'utf8');
        const backend = readFileSync(new URL('../src-tauri/src/lib.rs', import.meta.url), 'utf8')
            .split('.invoke_handler')[1]
            .split('])')[0];
        const capability = readFileSync(
            new URL('../src-tauri/capabilities/default.json', import.meta.url),
            'utf8'
        );

        expect(app).not.toContain('DownloadScreen');
        for (const command of ['fetch_releases', 'read_local_releases', 'download_install']) {
            expect(backend).not.toContain(command);
            expect(capability).not.toContain(command.replaceAll('_', '-'));
        }
        for (const retired of [
            '../src/screens/DownloadScreen',
            '../src/components/VersionCard',
            '../src/services/releases.ts',
            '../src/types/releases.ts',
            '../src-tauri/src/commands/download.rs',
            '../src-tauri/src/commands/download',
        ]) {
            expect(existsSync(new URL(retired, import.meta.url))).toBe(false);
        }
        const cargo = readFileSync(new URL('../src-tauri/Cargo.toml', import.meta.url), 'utf8');
        expect(cargo).not.toMatch(/^reqwest\s*=|^futures-util\s*=/mu);
        expect(cargo).not.toMatch(/^(?:zip|tar|flate2)\s*=/mu);
        expect(cargo).toMatch(/^tauri-build\s*=\s*\{[^\n]*optional\s*=\s*true[^\n]*\}$/mu);
        expect(cargo).toMatch(/desktop\s*=\s*\[[^\]]*"dep:tauri-build"/mu);
        expect(cargo).not.toMatch(/^\[dev-dependencies\][\s\S]*?^tauri\s*=/mu);
        const logsAdapter = readFileSync(
            new URL('../src-tauri/src/commands/logs.rs', import.meta.url),
            'utf8'
        );
        const logsCore = readFileSync(
            new URL('../src-tauri/src/log_core.rs', import.meta.url),
            'utf8'
        );
        expect(logsAdapter).toContain('download_logs');
        expect(logsCore).toContain('voboost-logs-');
        expect(logsCore).toContain('pub fn write_archive(');
        expect(logsCore).toContain('/usr/bin/tar');
        expect(logsCore).toContain('GetSystemDirectoryW');
        expect(logsCore).toContain('xz:compression-level=9');
        expect(logsCore).not.toContain('zip::');
    });

    it('removes the legacy install descriptor from the complete runtime graph', () => {
        const modules = readFileSync(
            new URL('../src-tauri/src/commands/mod.rs', import.meta.url),
            'utf8'
        );
        const runner = readFileSync(
            new URL('../src-tauri/src/commands/cli_runner.rs', import.meta.url),
            'utf8'
        );

        expect(modules).not.toMatch(/\bmod\s+install\s*;/u);
        expect(existsSync(new URL('../src-tauri/src/commands/install.rs', import.meta.url))).toBe(
            false
        );
        expect(runner).toContain('PackagedProduct::open');
        expect(runner).not.toContain('InstallDescriptor');
        expect(runner).not.toContain('install.json');
        expect(runner).not.toContain('base.apk');
        expect(runner).not.toContain('voboost-inject');
    });

    it('classifies CLI mode and performs native GUI preflight before Tauri initialization', () => {
        const backend = readFileSync(new URL('../src-tauri/src/lib.rs', import.meta.url), 'utf8');
        const modules = readFileSync(
            new URL('../src-tauri/src/commands/mod.rs', import.meta.url),
            'utf8'
        );
        const cargo = readFileSync(new URL('../src-tauri/Cargo.toml', import.meta.url), 'utf8');
        const adb = readFileSync(
            new URL('../src-tauri/src/commands/adb.rs', import.meta.url),
            'utf8'
        );
        const platform = readFileSync(
            new URL('../src-tauri/src/commands/platform.rs', import.meta.url),
            'utf8'
        );

        expect(backend.indexOf('parse_process_launch(process_arguments)')).toBeLessThan(
            backend.indexOf('tauri::Builder::default()')
        );
        expect(backend.indexOf('gui_webview2_preflight()')).toBeLessThan(
            backend.indexOf('tauri::Builder::default()')
        );
        expect(backend.indexOf('verify_current_package()')).toBeLessThan(
            backend.indexOf('tauri::Builder::default()')
        );
        expect(backend).toContain('PackagedProduct::open_current()?');
        expect(backend).toContain('MessageBoxW');
        expect(backend).not.toContain('WebView2 bootstrapper');
        expect(modules).not.toContain('mod download');
        expect(`${backend}\n${adb}\n${platform}\n${cargo}`).not.toMatch(/\btauri_plugin_cli\b/u);
        expect(`${adb}\n${platform}`).not.toContain('app.cli()');
    });
});
