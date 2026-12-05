import { invoke } from '@tauri-apps/api/core';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
    getDevices,
    runDeviceInstall,
    runDeviceUpdate,
    runRestore,
    runUninstall,
    startAdbServer,
} from '../src/services/adb';
import { downloadLogs } from '../src/services/logs';
import {
    inspectInstallerStartup,
    retryCurrentOperation,
    setStartupMode,
} from '../src/services/management';
import { getPlatformOverride, hasUsbTypeC, requestAppExit } from '../src/services/platform';

const invokeMock = vi.mocked(invoke);

describe('frontend authority adapters', () => {
    beforeEach(() => invokeMock.mockReset());

    it('exposes only the closed install, update, restore, and uninstall command shapes', async () => {
        invokeMock.mockResolvedValue(undefined);

        await startAdbServer();
        await runDeviceInstall('vehicle-1');
        await runDeviceUpdate('vehicle-1');
        await runRestore('vehicle-1');
        await runUninstall('vehicle-1');

        expect(invokeMock.mock.calls).toEqual([
            ['start_adb_server'],
            [
                'run_device_install',
                {
                    deviceSerial: 'vehicle-1',
                    force: false,
                },
            ],
            ['run_device_update', { deviceSerial: 'vehicle-1' }],
            ['run_device_restore', { deviceSerial: 'vehicle-1' }],
            ['run_device_uninstall', { deviceSerial: 'vehicle-1' }],
        ]);
    });

    it('binds inspection, management, diagnostics, and platform calls to typed arguments', async () => {
        invokeMock.mockResolvedValue(undefined);

        await inspectInstallerStartup('vehicle-2');
        await setStartupMode('vehicle-2', 'hidden');
        await retryCurrentOperation('vehicle-2', 'restore', '77'.repeat(32), 21);
        await downloadLogs('vehicle-2');
        await hasUsbTypeC();
        await requestAppExit();

        expect(invokeMock.mock.calls).toEqual([
            ['inspect_installer_startup', { deviceSerial: 'vehicle-2' }],
            ['set_startup_mode', { deviceSerial: 'vehicle-2', mode: 'hidden' }],
            [
                'retry_current_operation',
                {
                    deviceSerial: 'vehicle-2',
                    operation: 'restore',
                    expectedTransactionId: '77'.repeat(32),
                    expectedStatusSequence: 21,
                },
            ],
            ['download_logs', { deviceSerial: 'vehicle-2' }],
            ['has_usb_type_c'],
            ['request_app_exit'],
        ]);
    });

    it('returns backend values without widening or rewriting their runtime identity', async () => {
        const devices = [{ serial: 'vehicle-3', state: 'device', model: 'Voyah', usb: '1-1' }];
        invokeMock
            .mockResolvedValueOnce(devices)
            .mockResolvedValueOnce(null)
            .mockResolvedValueOnce({ family: 'linux', generation: 'new' });

        expect(await getDevices()).toBe(devices);
        expect(await downloadLogs('vehicle-3')).toBeNull();
        expect(await getPlatformOverride()).toEqual({ family: 'linux', generation: 'new' });
        expect(invokeMock.mock.calls).toEqual([
            ['get_devices'],
            ['download_logs', { deviceSerial: 'vehicle-3' }],
            ['get_platform_override'],
        ]);
    });
});
