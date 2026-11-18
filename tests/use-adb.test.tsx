// @vitest-environment jsdom

import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useAdbDevices } from '../src/hooks/useAdb';

const adb = vi.hoisted(() => ({
    getDevices: vi.fn(),
    startAdbServer: vi.fn(),
}));

vi.mock('../src/services/adb', () => adb);

describe('useAdbDevices target selection', () => {
    beforeEach(() => {
        vi.resetAllMocks();
        adb.startAdbServer.mockResolvedValue(undefined);
    });

    it('refuses to select an implicit target when multiple devices are ready', async () => {
        adb.getDevices.mockResolvedValue([
            { serial: 'SERIAL-1', state: 'device', model: 'One', usb: '1-1' },
            { serial: 'SERIAL-2', state: 'device', model: 'Two', usb: '1-2' },
        ]);
        const { result } = renderHook(() => useAdbDevices());

        await act(async () => result.current.startPolling());
        await waitFor(() => expect(result.current.devices).toHaveLength(2));

        expect(result.current.connectedDevice).toBeUndefined();
        expect(result.current.error).toContain('Multiple authorized devices connected');
        expect(result.current.error).toContain('SERIAL-1');
        expect(result.current.error).toContain('SERIAL-2');

        act(() => result.current.stopPolling());
    });
});
