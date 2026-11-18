// @vitest-environment jsdom
import { act, renderHook } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useInstall } from '../src/hooks/useInstall';
import { useAppStore } from '../src/store';

const adb = vi.hoisted(() => ({
    runDeviceInstall: vi.fn(),
    runRestore: vi.fn(),
    runUninstall: vi.fn(),
}));
vi.mock('../src/services/adb', () => adb);

it('an unmounted old operation cannot publish into a new session on the same device', async () => {
    useAppStore.getState().reset();
    let complete!: () => void;
    adb.runRestore.mockReturnValue(
        new Promise<void>((resolve) => {
            complete = resolve;
        })
    );
    const device = { serial: 'vehicle-A', state: 'device', model: 'A', usb: '1' };
    useAppStore.setState({ connectedDevice: device, isRestoreing: true });
    const old = renderHook(() => useInstall());
    await act(async () => {
        await old.result.current.initializeInstall();
    });
    let pending!: Promise<void>;
    await act(async () => {
        pending = old.result.current.startInstall();
    });
    old.unmount();
    useAppStore.getState().reset();
    useAppStore.setState({
        connectedDevice: device,
        isRestoreing: false,
        installStatus: 'idle',
        error: null,
    });
    await act(async () => {
        complete();
        await pending;
    });
    expect(useAppStore.getState().installStatus).toBe('idle');
    expect(useAppStore.getState().installSteps).toEqual([]);
});

it('reset invalidates a held operation even while its hook stays mounted', async () => {
    useAppStore.getState().reset();
    let finish!: () => void;
    adb.runRestore.mockReturnValue(
        new Promise<void>((resolve) => {
            finish = resolve;
        })
    );
    const device = { serial: 'vehicle-A', state: 'device', model: 'A', usb: '1' };
    useAppStore.setState({ connectedDevice: device, isRestoreing: true });
    const hook = renderHook(() => useInstall());
    await act(async () => {
        await hook.result.current.initializeInstall();
    });
    let pending!: Promise<void>;
    await act(async () => {
        pending = hook.result.current.startInstall();
    });
    await act(async () => {
        useAppStore.getState().reset();
        useAppStore.getState().setConnectedDevice(device);
    });
    await act(async () => {
        finish();
        await pending;
    });
    expect(useAppStore.getState().installStatus).toBe('idle');
    hook.unmount();
});
