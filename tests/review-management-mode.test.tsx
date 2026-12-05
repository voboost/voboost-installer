// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { FluentProvider, webLightTheme } from '@fluentui/react-components';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import i18n from '../src/i18n';
import { ManagementScreen } from '../src/screens/ManagementScreen';
import type { StartupInspection } from '../src/types/management';

const services = vi.hoisted(() => ({
    downloadLogs: vi.fn(),
    requestAppExit: vi.fn(),
    runRestore: vi.fn(),
    runUninstall: vi.fn(),
    setStartupMode: vi.fn(),
}));

vi.mock('../src/services/adb', () => ({
    runRestore: services.runRestore,
    runUninstall: services.runUninstall,
}));
vi.mock('../src/services/logs', () => ({ downloadLogs: services.downloadLogs }));
vi.mock('../src/services/management', () => ({ setStartupMode: services.setStartupMode }));
vi.mock('../src/services/platform', () => ({ requestAppExit: services.requestAppExit }));

const inspection: Extract<StartupInspection, { route: 'management' }> = {
    route: 'management',
    deviceSerial: 'vehicle-1',
    installerVersion: '1.0.0-beta1',
    installedVersion: '1.0.0-alpha9',
    versionRelation: 'newer',
    health: 'degraded',
    startupMode: 'hidden',
    daemonStatus: 'running',
    activeGeneration: 'generation-0007',
    lastOperation: null,
    actions: {
        startupMode: true,
        restore: true,
        logs: true,
        uninstall: true,
        upgrade: true,
        injectionAdmission: false,
    },
    diagnostic: 'stock firmware identity changed',
};

describe('ManagementScreen operations', () => {
    beforeEach(async () => {
        vi.resetAllMocks();
        services.downloadLogs.mockResolvedValue('/tmp/voboost-logs.tar.xz');
        services.requestAppExit.mockResolvedValue(undefined);
        services.runRestore.mockResolvedValue(undefined);
        services.runUninstall.mockResolvedValue(undefined);
        services.setStartupMode.mockResolvedValue(undefined);
        await i18n.changeLanguage('en');
    });

    afterEach(cleanup);

    it('review: synchronizes mode after a new inspection', async () => {
        const onRefresh = vi.fn().mockResolvedValue(undefined);
        const view = render(
            <FluentProvider theme={webLightTheme}>
                <ManagementScreen inspection={inspection} onRefresh={onRefresh} />
            </FluentProvider>
        );
        view.rerender(
            <FluentProvider theme={webLightTheme}>
                <ManagementScreen
                    inspection={{ ...inspection, deviceSerial: 'vehicle-2', startupMode: 'none' }}
                    onRefresh={onRefresh}
                />
            </FluentProvider>
        );
        expect(screen.getByRole('button', { name: 'Startup mode' })).toHaveTextContent(
            'Do not start'
        );
        expect(screen.getByRole('button', { name: 'Apply mode' })).toBeDisabled();
    });
    it('follows a new confirmed mode on the same serial until the user edits it', async () => {
        const onRefresh = vi.fn().mockResolvedValue(undefined);
        const content = (startupMode: 'none' | 'interface' | 'hidden') => (
            <FluentProvider theme={webLightTheme}>
                <ManagementScreen
                    inspection={{ ...inspection, startupMode }}
                    onRefresh={onRefresh}
                />
            </FluentProvider>
        );
        const view = render(content('hidden'));
        view.rerender(content('none'));
        expect(screen.getByRole('button', { name: 'Startup mode' })).toHaveTextContent(
            'Do not start'
        );
        expect(screen.getByRole('button', { name: 'Apply mode' })).toBeDisabled();
        fireEvent.click(screen.getByRole('button', { name: 'Startup mode' }));
        fireEvent.click(await screen.findByRole('menuitem', { name: 'Without the Voboost tab' }));
        view.rerender(content('interface'));
        expect(screen.getByRole('button', { name: 'Startup mode' })).toHaveTextContent(
            'Without the Voboost tab'
        );
        expect(screen.getByRole('button', { name: 'Apply mode' })).toBeEnabled();
    });
});
