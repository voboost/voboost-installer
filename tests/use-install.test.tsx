// @vitest-environment jsdom

import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useInstall } from '../src/hooks/useInstall';
import { useAppStore } from '../src/store';

const adb = vi.hoisted(() => ({
    runDeviceInstall: vi.fn(),
    runRestore: vi.fn(),
    runUninstall: vi.fn(),
}));

vi.mock('../src/services/adb', () => adb);

const device = { serial: 'vehicle-1', state: 'device', model: 'Voyah Free', usb: '1-1' };

describe('useInstall operation authority', () => {
    beforeEach(() => {
        vi.resetAllMocks();
        adb.runDeviceInstall.mockResolvedValue(undefined);
        adb.runRestore.mockResolvedValue(undefined);
        adb.runUninstall.mockResolvedValue(undefined);
        useAppStore.getState().reset();
    });

    it('keeps partial removal as a warning without claiming complete success', async () => {
        adb.runUninstall.mockResolvedValueOnce({ state: 'partial' });
        useAppStore.setState({ connectedDevice: device, isUninstalling: true });
        const { result } = renderHook(() => useInstall());
        await act(async () => {
            await result.current.initializeInstall();
        });
        await act(async () => {
            await result.current.startInstall();
        });
        expect(adb.runUninstall).toHaveBeenCalledTimes(1);
        expect(useAppStore.getState().installStatus).toBe('warnings');
        expect(useAppStore.getState().error).toBeNull();
    });

    it('passes forced reapply only for the selected reinstall target and never uninstalls', async () => {
        useAppStore.setState({
            connectedDevice: device,
            reinstallSerial: device.serial,
        });
        const { result } = renderHook(() => useInstall());
        await act(async () => {
            await result.current.initializeInstall();
        });
        await act(async () => {
            await result.current.startInstall();
        });
        expect(adb.runDeviceInstall).toHaveBeenCalledWith('vehicle-1', true);
        expect(adb.runUninstall).not.toHaveBeenCalled();
    });

    it('refuses initialization without one selected device', async () => {
        const { result } = renderHook(() => useInstall());

        await act(async () => {
            expect(await result.current.initializeInstall()).toBe(false);
        });

        expect(useAppStore.getState().error).toBe('No connected device selected.');
        expect(useAppStore.getState().installSteps).toEqual([]);
    });

    it.each([
        ['install', false, false, 'Install Voboost'],
        ['restore', false, true, 'Restore Voboost'],
        ['uninstall', true, false, 'Remove Voboost'],
    ] as const)(
        'initializes and completes the one closed %s operation',
        async (operation, uninstalling, restoring, label) => {
            useAppStore.setState({
                connectedDevice: device,
                language: 'en',
                isUninstalling: uninstalling,
                isRestoreing: restoring,
            });
            const { result } = renderHook(() => useInstall());

            await act(async () => {
                expect(await result.current.initializeInstall()).toBe(true);
            });
            expect(useAppStore.getState().installSteps).toEqual([
                {
                    id: operation,
                    executionKey: `device:${operation}`,
                    label,
                    status: 'pending',
                },
            ]);

            await act(async () => result.current.startInstall());

            if (operation === 'install') {
                expect(adb.runDeviceInstall).toHaveBeenCalledWith('vehicle-1', false);
            } else if (operation === 'restore') {
                expect(adb.runRestore).toHaveBeenCalledWith('vehicle-1');
            } else {
                expect(adb.runUninstall).toHaveBeenCalledWith('vehicle-1');
            }
            expect(useAppStore.getState().installStatus).toBe('success');
            expect(useAppStore.getState().installSteps[0]).toMatchObject({ status: 'success' });
        }
    );

    it('installs without a consent token', async () => {
        useAppStore.setState({ connectedDevice: device });
        const { result } = renderHook(() => useInstall());
        await act(async () => {
            await result.current.initializeInstall();
        });
        await act(async () => {
            await result.current.startInstall();
        });
        expect(adb.runDeviceInstall).toHaveBeenCalledWith('vehicle-1', false);
        expect(useAppStore.getState().installStatus).toBe('success');
    });

    it('preserves a backend failure on the one visible operation step', async () => {
        adb.runRestore.mockRejectedValue(new Error('installed recovery authority rejected'));
        useAppStore.setState({ connectedDevice: device, isRestoreing: true });
        const { result } = renderHook(() => useInstall());
        await act(async () => {
            await result.current.initializeInstall();
        });

        await act(async () => result.current.startInstall());

        expect(useAppStore.getState().installStatus).toBe('error');
        expect(useAppStore.getState().error).toBe('installed recovery authority rejected');
        expect(useAppStore.getState().installSteps[0]).toMatchObject({
            status: 'error',
            errorMessage: 'installed recovery authority rejected',
        });
    });

    it('preserves a raw post-completion readiness diagnostic for authoritative reinspection', async () => {
        const diagnostic =
            'device operation completed, but readiness was not confirmed: daemon status is stopped';
        adb.runRestore.mockRejectedValue(diagnostic);
        useAppStore.setState({ connectedDevice: device, isRestoreing: true });
        const { result } = renderHook(() => useInstall());
        await act(async () => {
            await result.current.initializeInstall();
            await result.current.startInstall();
        });

        expect(useAppStore.getState().error).toBe(diagnostic);
        expect(useAppStore.getState().installStatus).toBe('error');
    });

    it('does not start another operation while the store already reports running', async () => {
        useAppStore.setState({
            connectedDevice: device,
            installStatus: 'running',
        });
        const { result } = renderHook(() => useInstall());

        await act(async () => result.current.startInstall());

        expect(adb.runDeviceInstall).not.toHaveBeenCalled();
        expect(adb.runRestore).not.toHaveBeenCalled();
        expect(adb.runUninstall).not.toHaveBeenCalled();
        await waitFor(() => expect(result.current.isInstalling).toBe(false));
    });

    it.each([
        ['success', true],
        ['error', true],
        ['success', false],
        ['error', false],
    ] as const)(
        'retains the owned %s outcome across reboot (reconnected: %s)',
        async (outcome, reconnect) => {
            let resolve!: () => void;
            let reject!: (error: Error) => void;
            adb.runRestore.mockReturnValue(
                new Promise<void>((yes, no) => {
                    resolve = yes;
                    reject = no;
                })
            );
            useAppStore.setState({ connectedDevice: device, isRestoreing: true });
            const { result } = renderHook(() => useInstall());
            await act(async () => {
                await result.current.initializeInstall();
            });
            let running!: Promise<void>;
            await act(async () => {
                running = result.current.startInstall();
            });
            const epoch = useAppStore.getState().operationEpoch;
            act(() => {
                useAppStore.getState().setConnectedDevice(null);
            });
            expect(useAppStore.getState().operationEpoch).toBe(epoch);
            if (reconnect)
                act(() => {
                    useAppStore.getState().setConnectedDevice(device);
                });
            await act(async () => {
                if (outcome === 'success') resolve();
                else reject(new Error('readiness failed after reboot'));
                await running;
            });
            expect(useAppStore.getState().installStatus).toBe(outcome);
        }
    );

    it('drops the terminal outcome when the user switched devices before completion (I2)', async () => {
        // A settles after the user selected B: neither B's global status nor
        // steps may claim A's outcome. The past must not publish.
        let releaseA!: (value: undefined) => void;
        adb.runRestore.mockReturnValue(
            new Promise<void>((resolve) => {
                releaseA = () => resolve(undefined);
            })
        );
        useAppStore.setState({
            connectedDevice: { serial: 'vehicle-A', state: 'device', model: 'A', usb: '1-1' },
            isRestoreing: true,
        });
        const { result } = renderHook(() => useInstall());
        await act(async () => {
            await result.current.initializeInstall();
        });

        let running!: Promise<void>;
        await act(async () => {
            running = result.current.startInstall();
        });
        // While A's restore promise is still pending, the user deviceswitches.
        await act(async () => {
            useAppStore.getState().setConnectedDevice(null);
            useAppStore.getState().setConnectedDevice({
                serial: 'vehicle-B',
                state: 'device',
                model: 'B',
                usb: '1-2',
            });
            useAppStore.getState().setConnectedDevice({
                serial: 'vehicle-A',
                state: 'device',
                model: 'A',
                usb: '1-1',
            });
            releaseA(undefined);
        });
        await act(async () => {
            await running;
        });

        expect(useAppStore.getState().installStatus).not.toBe('success');
        expect(useAppStore.getState().installSteps.some((step) => step.status === 'success')).toBe(
            false
        );
        await waitFor(() => expect(result.current.isInstalling).toBe(false));
    });

    it('drops a late terminal error after explicit reset (I2)', async () => {
        let rejectA!: (error: Error) => void;
        adb.runRestore.mockReturnValue(
            new Promise<void>((_, reject) => {
                rejectA = reject;
            })
        );
        useAppStore.setState({
            connectedDevice: { serial: 'vehicle-A', state: 'device', model: 'A', usb: '1-1' },
            isRestoreing: true,
        });
        const { result } = renderHook(() => useInstall());
        await act(async () => {
            await result.current.initializeInstall();
        });

        let running!: Promise<void>;
        await act(async () => {
            running = result.current.startInstall();
        });
        await act(async () => {
            useAppStore.getState().reset();
            rejectA(new Error('device A vanished mid-restore'));
        });
        await act(async () => {
            await running;
        });

        // B's UI must not show A's error as a global error banner.
        expect(useAppStore.getState().installStatus).not.toBe('error');
        expect(useAppStore.getState().error).toBeNull();
        await waitFor(() => expect(result.current.isInstalling).toBe(false));
    });

    it('releases B from revoked A ownership and ignores A settling during B', async () => {
        let resolveA!: () => void;
        let resolveB!: () => void;
        adb.runRestore
            .mockImplementationOnce(
                () =>
                    new Promise<void>((resolve) => {
                        resolveA = resolve;
                    })
            )
            .mockImplementationOnce(
                () =>
                    new Promise<void>((resolve) => {
                        resolveB = resolve;
                    })
            );
        useAppStore.setState({ connectedDevice: device, isRestoreing: true });
        const { result } = renderHook(() => useInstall());
        await act(async () => {
            await result.current.initializeInstall();
        });
        let first!: Promise<void>;
        act(() => {
            first = result.current.startInstall();
        });
        act(() => {
            useAppStore.getState().setConnectedDevice({ ...device, serial: 'vehicle-B' });
        });
        expect(useAppStore.getState().installStatus).toBe('idle');
        expect(useAppStore.getState().installSteps[0].status).toBe('pending');
        expect(result.current.isInstalling).toBe(false);
        let second!: Promise<void>;
        act(() => {
            second = result.current.startInstall();
        });
        expect(adb.runRestore).toHaveBeenLastCalledWith('vehicle-B');
        await act(async () => {
            resolveA();
            await first;
        });
        expect(result.current.isInstalling).toBe(true);
        expect(useAppStore.getState().installStatus).toBe('running');
        await act(async () => {
            resolveB();
            await second;
        });
        expect(useAppStore.getState().installStatus).toBe('success');
    });

    it('retries installation after failure without a consent token', async () => {
        adb.runDeviceInstall.mockRejectedValueOnce(new Error('installation failed'));
        useAppStore.setState({ connectedDevice: device });
        const { result } = renderHook(() => useInstall());
        await act(async () => {
            await result.current.initializeInstall();
        });
        await act(async () => {
            await result.current.startInstall();
        });
        expect(useAppStore.getState().installStatus).toBe('error');
        await act(async () => {
            await result.current.startInstall();
        });
        expect(adb.runDeviceInstall).toHaveBeenCalledTimes(2);
        expect(useAppStore.getState().installStatus).toBe('success');
    });
});
