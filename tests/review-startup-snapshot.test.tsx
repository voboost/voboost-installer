// @vitest-environment jsdom

import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useStartupInspection } from '../src/hooks/useStartupInspection';
import { useAppStore } from '../src/store';
import type { StartupInspection } from '../src/types/management';

const managementService = vi.hoisted(() => ({
    inspectInstallerStartup: vi.fn(),
}));

const adbDevices = vi.hoisted(() => ({
    useAdbDevices: vi.fn(),
}));

vi.mock('../src/services/management', () => managementService);
vi.mock('../src/hooks/useAdb', () => ({ useAdbDevices: adbDevices.useAdbDevices }));

function adbStateFor(serial: string | null) {
    return {
        connectedDevice: serial ? { serial, state: 'device', model: 'V', usb: '1-1' } : null,
        error: serial ? null : 'no devices',
        hasPolled: true,
        startPolling: vi.fn(),
        stopPolling: vi.fn(),
    };
}

const inspectionFor = (serial: string): StartupInspection =>
    ({
        deviceSerial: serial,
        operation: { kind: 'none' },
    }) as unknown as StartupInspection;

describe('useStartupInspection invalidation epochs', () => {
    beforeEach(() => {
        vi.resetAllMocks();
        managementService.inspectInstallerStartup.mockReset();
        useAppStore.getState().reset();
    });

    it('advances the epoch on absence so an in-flight stale result never publishes (I1)', async () => {
        let releaseA!: (value: StartupInspection) => void;
        managementService.inspectInstallerStartup.mockReturnValue(
            new Promise<StartupInspection>((resolve) => {
                releaseA = resolve;
            })
        );
        adbDevices.useAdbDevices.mockReturnValue(adbStateFor('vehicle-A'));
        const { result, rerender } = renderHook(() => useStartupInspection());

        // Inspection for A is in flight when the device disconnects.
        await waitFor(() => expect(managementService.inspectInstallerStartup).toHaveBeenCalled());
        adbDevices.useAdbDevices.mockReturnValue(adbStateFor(null));
        rerender();

        // The in-flight A result settles after the absence epoch advanced:
        await act(async () => {
            releaseA(inspectionFor('vehicle-A'));
        });

        // The stale A snapshot must NOT be published into the absent context.
        expect(result.current.inspection).toBeNull();
    });

    it('review: clears old snapshot before a replacement probe completes', async () => {
        managementService.inspectInstallerStartup.mockResolvedValue(inspectionFor('vehicle-A'));
        adbDevices.useAdbDevices.mockReturnValue(adbStateFor('vehicle-A'));
        const { result, rerender } = renderHook(() => useStartupInspection());
        await waitFor(() => expect(result.current.inspection).not.toBeNull());

        // User re-plugs a different device: the old snapshot must not stay
        // visible as authoritative context while the new probe runs.
        let releaseB!: (value: StartupInspection) => void;
        managementService.inspectInstallerStartup.mockReturnValueOnce(
            new Promise<StartupInspection>((resolve) => {
                releaseB = resolve;
            })
        );
        adbDevices.useAdbDevices.mockReturnValue(adbStateFor('vehicle-B'));
        rerender();
        await waitFor(() =>
            expect(managementService.inspectInstallerStartup).toHaveBeenCalledWith('vehicle-B')
        );
        expect(result.current.inspection).toBeNull();
        await act(async () => {
            releaseB(inspectionFor('vehicle-B'));
        });

        await waitFor(() => {
            expect(result.current.inspection).not.toBeNull();
            expect((result.current.inspection as StartupInspection).deviceSerial).toBe('vehicle-B');
        });
    });

    it('does not revive an old snapshot when the same serial reconnects before the new response', async () => {
        const a = adbStateFor('vehicle-A');
        adbDevices.useAdbDevices.mockReturnValue(a);
        managementService.inspectInstallerStartup.mockResolvedValue(inspectionFor('vehicle-A'));
        const view = renderHook(() => useStartupInspection());
        await waitFor(() => expect(view.result.current.inspection).not.toBeNull());
        adbDevices.useAdbDevices.mockReturnValue(adbStateFor(null));
        view.rerender();
        managementService.inspectInstallerStartup.mockReturnValue(new Promise(() => {}));
        adbDevices.useAdbDevices.mockReturnValue(a);
        view.rerender();
        await waitFor(() => expect(view.result.current.inspection).toBeNull());
        expect(view.result.current.ready).toBe(false);
        view.unmount();
    });
});
