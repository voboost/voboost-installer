// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useDeviceCompatibility } from '../src/hooks/useDeviceCompatibility';
import { invoke } from '@tauri-apps/api/core';
import {
    inspectDeviceCompatibility,
    type DeviceCompatibility,
} from '../src/services/compatibility';
const supported = (deviceSerial: string): DeviceCompatibility => ({
    schemaVersion: 1,
    deviceSerial,
    status: 'supported',
    facts: {
        chip: { value: '8155' },
        vehicle: { value: 'free' },
        android: { value: 9 },
        market: { value: 'china' },
    },
});
describe('OEM compatibility observation sessions', () => {
    beforeEach(() => {
        vi.mocked(invoke).mockReset();
    });
    afterEach(cleanup);
    it('invalidates cached facts on disconnect even when the serial is unchanged', async () => {
        vi.mocked(invoke).mockResolvedValueOnce(supported('same'));
        const view = renderHook(({ connected }) => useDeviceCompatibility('same', connected), {
            initialProps: { connected: true },
        });
        await waitFor(() => expect(view.result.current?.result?.status).toBe('supported'));
        view.rerender({ connected: false });
        expect(view.result.current).toBeUndefined();
        let resolve!: (value: DeviceCompatibility) => void;
        vi.mocked(invoke).mockImplementationOnce(
            () =>
                new Promise((done) => {
                    resolve = done as typeof resolve;
                })
        );
        view.rerender({ connected: true });
        expect(view.result.current).toBeUndefined();
        await act(async () => resolve(supported('same')));
        await waitFor(() => expect(view.result.current?.result?.status).toBe('supported'));
        expect(invoke).toHaveBeenCalledTimes(2);
    });
    it('rejects an old response after a same-serial reconnect while the replacement probe is pending', async () => {
        const pending: ((value: DeviceCompatibility) => void)[] = [];
        vi.mocked(invoke).mockImplementation(
            () => new Promise((resolve) => pending.push(resolve as (typeof pending)[number]))
        );
        const view = renderHook(({ connected }) => useDeviceCompatibility('same', connected), {
            initialProps: { connected: true },
        });
        view.rerender({ connected: false });
        view.rerender({ connected: true });
        await act(async () => pending[0](supported('same')));
        expect(view.result.current).toBeUndefined();
        await act(async () => pending[1](supported('same')));
        await waitFor(() => expect(view.result.current?.result?.status).toBe('supported'));
    });
    it('fails closed for mismatched serial, schema and incomplete supported facts', async () => {
        for (const response of [
            { ...supported('foreign') },
            { ...supported('same'), schemaVersion: 2 },
            { ...supported('same'), facts: {} },
        ]) {
            vi.mocked(invoke).mockResolvedValueOnce(response);
            await expect(inspectDeviceCompatibility('same')).rejects.toThrow();
        }
    });
});
