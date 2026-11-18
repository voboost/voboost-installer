// @vitest-environment jsdom
import { act, cleanup, renderHook } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { useAdbDevices } from '../src/hooks/useAdb';
import { useDeviceCompatibility } from '../src/hooks/useDeviceCompatibility';
import type { DeviceCompatibility } from '../src/services/compatibility';

const serial = '127.0.0.1:5583';
const device = { serial, state: 'device', model: 'Android_SDK_built_for_arm64' };
const supported: DeviceCompatibility = {
    schemaVersion: 1,
    deviceSerial: serial,
    status: 'supported',
    facts: {
        chip: { value: '8155' },
        vehicle: { value: 'free' },
        android: { value: 9 },
        market: { value: 'china' },
    },
};

describe('device polling and OEM observation reconnect', () => {
    afterEach(() => {
        cleanup();
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it('resumes same-serial admission in a hidden document only after a fresh OEM inspection', async () => {
        vi.useFakeTimers();
        vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
        let devices = [device];
        let finishInspection!: (result: DeviceCompatibility) => void;
        let inspections = 0;
        vi.mocked(invoke).mockReset();
        vi.mocked(invoke).mockImplementation((command) => {
            if (command === 'start_adb_server') return Promise.resolve(undefined);
            if (command === 'get_devices')
                return Promise.resolve(devices.map((item) => ({ ...item })));
            if (command === 'inspect_device_compatibility') {
                inspections += 1;
                return inspections === 1
                    ? Promise.resolve(supported)
                    : new Promise((resolve) => {
                          finishInspection = resolve;
                      });
            }
            return Promise.reject(new Error(`Unexpected command: ${command}`));
        });
        const view = renderHook(() => {
            const adb = useAdbDevices();
            const compatibility = useDeviceCompatibility(
                adb.connectedDevice?.serial,
                !!adb.connectedDevice && !adb.error
            );
            return { adb, compatibility };
        });
        await act(async () => view.result.current.adb.startPolling());
        expect(view.result.current.compatibility?.result?.status).toBe('supported');
        devices = [];
        await act(async () => vi.advanceTimersByTimeAsync(2000));
        expect(view.result.current.adb.connectedDevice).toBeUndefined();
        expect(view.result.current.compatibility).toBeUndefined();
        devices = [device];
        await act(async () => vi.advanceTimersByTimeAsync(2000));
        expect(view.result.current.adb.connectedDevice?.serial).toBe(serial);
        expect(view.result.current.compatibility).toBeUndefined();
        expect(inspections).toBe(2);
        await act(async () => finishInspection(supported));
        expect(view.result.current.compatibility?.result?.status).toBe('supported');
        await act(async () => vi.advanceTimersByTimeAsync(2000));
        expect(inspections).toBe(2);
        expect(view.result.current.compatibility?.result?.status).toBe('supported');
    });
});
