// @vitest-environment jsdom
import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { useInstallerProgress } from '../src/hooks/useInstallerProgress';
import { useInstall } from '../src/hooks/useInstall';
import { useAppStore } from '../src/store';

const events = vi.hoisted(() => ({
    listen: vi.fn(),
    stop: vi.fn(),
    handler: undefined as
        | ((event: {
              payload: { level: string; message: string; timestamp?: string; sequence?: number };
          }) => void)
        | undefined,
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: events.listen }));
const operations = vi.hoisted(() => ({
    runDeviceInstall: vi.fn(),
    runRestore: vi.fn(),
    runUninstall: vi.fn(),
}));
vi.mock('../src/services/adb', () => operations);

beforeEach(() => {
    useAppStore.getState().reset();
    events.stop.mockClear();
    events.listen.mockImplementation(async (_name, callback) => {
        events.handler = callback;
        return events.stop;
    });
});

it('retains native debug records for copy while preserving stage records', async () => {
    const hook = renderHook(useInstallerProgress);
    await waitFor(() =>
        expect(events.listen).toHaveBeenCalledWith('installer-progress', expect.any(Function))
    );
    act(() => {
        events.handler?.({
            payload: {
                level: 'info',
                message: 'Installing the Voboost application',
                timestamp: '2026-10-26T07:00:00.123Z',
                sequence: 42,
            },
        });
        events.handler?.({ payload: { level: 'DEBUG', message: 'wait-device' } });
        events.handler?.({
            payload: { level: 'INFO', message: 'Checking Voboost services after restart' },
        });
    });
    expect(useAppStore.getState().installLog.map((entry) => entry.message)).toEqual([
        'Installing the Voboost application',
        'wait-device',
        'Checking Voboost services after restart',
    ]);
    expect(useAppStore.getState().installLog[0].timestamp).toBe('2026-10-26T07:00:00.123Z');
    expect(useAppStore.getState().installLog[0].sequence).toBe(42);
    hook.unmount();
    expect(events.stop).toHaveBeenCalledOnce();
});

it('shows only closed native milestones during an owned running operation without filling the log', async () => {
    const hook = renderHook(useInstallerProgress);
    await waitFor(() => expect(events.handler).toBeDefined());
    const emit = (message: string) =>
        act(() => events.handler?.({ payload: { level: 'milestone', message } }));
    emit('transfer');
    expect(useAppStore.getState().milestone).toBeNull();
    useAppStore.setState({ installStatus: 'running' });
    emit('transfer');
    expect(useAppStore.getState().milestone).toBe('transfer');
    emit('arbitrary-log-text');
    expect(useAppStore.getState().milestone).toBe('transfer');
    emit('restart');
    expect(useAppStore.getState().milestone).toBe('restart');
    emit('restart');
    expect(useAppStore.getState().milestoneHistory).toEqual(['transfer', 'restart']);
    expect(useAppStore.getState().installLog).toEqual([]);
    useAppStore.setState({ installStatus: 'success' });
    emit('apply');
    expect(useAppStore.getState().milestone).toBe('restart');
    hook.unmount();
});

it('starts a new owned run with preparation and clears received history on reset', async () => {
    let finish!: () => void;
    operations.runRestore.mockReturnValue(
        new Promise<void>((resolve) => {
            finish = resolve;
        })
    );
    useAppStore.setState({
        connectedDevice: { serial: 'vehicle-1', state: 'device', model: 'A9', usb: '1-1' },
        isRestoreing: true,
        milestone: 'cleanup',
        milestoneHistory: ['prepare', 'cleanup'],
    });
    const hook = renderHook(() => {
        useInstallerProgress();
        return useInstall();
    });
    await act(async () => {
        await hook.result.current.initializeInstall();
    });
    expect(useAppStore.getState().milestoneHistory).toEqual([]);
    let running!: Promise<void>;
    act(() => {
        running = hook.result.current.startInstall();
    });
    expect(useAppStore.getState().milestoneHistory).toEqual(['prepare']);
    act(() => {
        for (const message of ['prepare', 'transfer', 'transfer', 'apply'])
            events.handler?.({ payload: { level: 'milestone', message } });
    });
    expect(useAppStore.getState().milestoneHistory).toEqual(['prepare', 'transfer', 'apply']);
    await act(async () => {
        finish();
        await running;
    });
    expect(useAppStore.getState().milestoneHistory).toEqual(['prepare', 'transfer', 'apply']);
    act(() => useAppStore.getState().reset());
    expect(useAppStore.getState().milestoneHistory).toEqual([]);
    hook.unmount();
});
