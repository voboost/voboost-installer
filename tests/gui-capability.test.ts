import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

describe('main GUI capability', () => {
    it('keeps production ACL static and enables dynamic ACL only for GUI tests', () => {
        const manifest = readFileSync(new URL('../src-tauri/Cargo.toml', import.meta.url), 'utf8');
        const tauri = manifest.split('\n').find((line) => line.startsWith('tauri = '));
        expect(tauri).toContain('default-features = false');
        expect(tauri).not.toContain('dynamic-acl');
        expect(tauri).not.toContain('"compression"');
        for (const feature of ['wry', 'common-controls-v6', 'x11', 'dbus']) {
            expect(tauri).toContain(`"${feature}"`);
        }
        expect(manifest).toContain(
            'gui-test = ["desktop", "dep:tauri-plugin-wdio-webdriver", "tauri/dynamic-acl"]'
        );
    });
    it('restricts native theme overrides to the gui-test window builder', () => {
        const source = readFileSync(new URL('../src-tauri/src/lib.rs', import.meta.url), 'utf8');
        const block = source
            .split('#[cfg(feature = "gui-test")]\n                let window_builder = {')[1]
            ?.split('\n                };')[0];
        expect(block).toBeDefined();
        expect(block).toContain('std::env::var("VOBOOST_GUI_TEST_THEME")');
        expect(block).toContain('"light" => Some(tauri::Theme::Light)');
        expect(block).toContain('"dark" => Some(tauri::Theme::Dark)');
        expect(block).toContain('Err(std::env::VarError::NotPresent) => None');
        expect(block).toContain('VOBOOST_GUI_TEST_THEME must be light or dark');
        expect(block).toContain('.theme(theme)');
        expect(source.match(/std::env::var\("VOBOOST_GUI_TEST_THEME"\)/g)).toHaveLength(1);
    });

    it('keeps every diagnostic window ordinary and unfocused', () => {
        const source = readFileSync(new URL('../src-tauri/src/lib.rs', import.meta.url), 'utf8');
        const block = source
            .split('#[cfg(feature = "gui-test")]\n                let window_builder = {')[1]
            ?.split('\n                };')[0];
        expect(block).toContain('match std::env::var("VOBOOST_GUI_TEST_VISUAL")');
        expect(block).toContain('Ok(value) if value == "1"');
        expect(block).toContain('window_builder.focused(false).visible(true)');
        expect(source).not.toContain('.always_on_top(true)');
        expect(block).toContain(
            'Err(std::env::VarError::NotPresent) => window_builder.focused(false)'
        );
        expect(block).toContain('VOBOOST_GUI_TEST_VISUAL must be 1 or unset');
        expect(source.match(/std::env::var\("VOBOOST_GUI_TEST_VISUAL"\)/g)).toHaveLength(1);
        expect(block).not.toContain('.set_focus(');
    });

    it('grants the registered read-only compatibility command to the main GUI', () => {
        const permissions = readFileSync(
            new URL('../src-tauri/permissions/app.toml', import.meta.url),
            'utf8'
        );
        const compatibility = permissions
            .split('[[permission]]')
            .find((block) => block.includes('identifier = "allow-inspect-device-compatibility"'));
        expect(compatibility).toContain('commands.allow = ["inspect_device_compatibility"]');
    });

    it('contains only the exact frontend and typed application authority', () => {
        const capability = JSON.parse(
            readFileSync(new URL('../src-tauri/capabilities/default.json', import.meta.url), 'utf8')
        ) as { windows: string[]; permissions: string[] };

        expect(capability.windows).toEqual(['main']);
        expect(capability.permissions).toEqual([
            'core:app:allow-version',
            'core:event:allow-listen',
            'core:event:allow-unlisten',
            'os:allow-locale',
            'dialog:allow-open',
            'allow-copy-text',
            'allow-accept-license-for-session',
            'allow-request-app-exit',
            'allow-get-platform-override',
            'allow-has-usb-type-c',
            'allow-start-adb-server',
            'allow-get-devices',
            'allow-inspect-device-compatibility',
            'allow-run-device-install',
            'allow-run-device-restore',
            'allow-run-device-uninstall',
            'allow-inspect-installer-startup',
            'allow-retry-current-operation',
            'allow-set-startup-mode',
            'allow-download-logs',
        ]);
    });
});
