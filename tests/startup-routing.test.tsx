// @vitest-environment jsdom

import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { FluentProvider, webLightTheme } from '@fluentui/react-components';

import App from '../src/App';
import { invoke } from '@tauri-apps/api/core';
import i18n from '../src/i18n';
import { ManagementScreen } from '../src/screens/ManagementScreen';
import { useAppStore } from '../src/store';
import type { StartupInspection } from '../src/types/management';

const backend = vi.hoisted(() => ({ runRestore: vi.fn(), runUninstall: vi.fn() }));
vi.mock('../src/services/adb', async (importOriginal) => ({
    ...(await importOriginal<typeof import('../src/services/adb')>()),
    runRestore: backend.runRestore,
    runUninstall: backend.runUninstall,
}));

const startup = vi.hoisted(() => ({ useStartupInspection: vi.fn() }));

vi.mock('../src/hooks/useStartupInspection', () => startup);
vi.mock('../src/hooks/useDarkMode', () => ({ useDarkMode: () => false }));
vi.mock('@tauri-apps/api/app', () => ({ getVersion: () => new Promise(() => {}) }));

describe('device-first startup routing', () => {
    beforeEach(async () => {
        vi.clearAllMocks();
        useAppStore.getState().reset();
        await i18n.changeLanguage('en');
    });

    afterEach(cleanup);

    it('keeps explicit reinstall wizard mounted through a discovery gap', () => {
        startup.useStartupInspection.mockReturnValue({
            ready: false,
            diagnostic: null,
            refresh: vi.fn(),
            inspection: null,
        });
        useAppStore.setState({
            reinstallSerial: 'vehicle-1',
            currentStep: 'connection',
            connectedDevice: { serial: 'vehicle-1', state: 'device' },
        });
        render(<App />);
        expect(screen.getByRole('button', { name: 'Next' })).toBeInTheDocument();
        act(() => {
            useAppStore.getState().setConnectedDevice(null);
        });
        expect(screen.getByRole('button', { name: 'Next' })).toBeInTheDocument();
        expect(useAppStore.getState().currentStep).toBe('connection');
    });

    it('keeps the installation wizard hidden until startup inspection completes', () => {
        startup.useStartupInspection.mockReturnValue({
            ready: false,
            diagnostic: null,
            refresh: vi.fn(),
            inspection: null,
        });

        render(<App />);

        expect(screen.getByRole('progressbar')).toBeVisible();
        expect(screen.getByText('Checking the connected vehicle…')).toBeVisible();
        expect(screen.queryByText('Continue')).not.toBeInTheDocument();
        expect(screen.queryByText('License Agreement')).not.toBeInTheDocument();
    });

    it('resumes Connection without a consent step after reconnect inspection reroutes through loading', async () => {
        const initial = {
            ready: true,
            diagnostic: null,
            refresh: vi.fn(),
            inspection: {
                route: 'absent',
                deviceSerial: 'vehicle-1',
                installerVersion: '1.0.0-beta1',
            },
        };
        startup.useStartupInspection.mockReturnValue(initial);
        vi.mocked(invoke).mockImplementation(async (command) => {
            if (command === 'get_devices') return [];
            return undefined;
        });
        const view = render(<App />);
        fireEvent.click(screen.getByRole('button', { name: 'Continue' }));
        await waitFor(() => expect(useAppStore.getState().currentStep).toBe('connection'));
        expect(screen.getByRole('heading', { name: 'Connect to the vehicle' })).toBeVisible();
        expect(screen.queryByRole('checkbox', { name: /MIT/ })).not.toBeInTheDocument();
        startup.useStartupInspection.mockReturnValue({
            ...initial,
            ready: false,
            inspection: null,
        });
        view.rerender(<App />);
        expect(screen.getByText('Checking the connected vehicle…')).toBeVisible();
        startup.useStartupInspection.mockReturnValue(initial);
        view.rerender(<App />);
        expect(screen.queryByRole('button', { name: 'Continue' })).not.toBeInTheDocument();
        expect(screen.queryByRole('checkbox', { name: /MIT/ })).not.toBeInTheDocument();
        expect(screen.getByRole('button', { name: 'Next' })).toBeDisabled();
        expect(useAppStore.getState().currentStep).toBe('connection');
    });

    it('keeps the owned wizard mounted through reboot probes until backend readiness and completion', async () => {
        let finish!: () => void;
        backend.runRestore.mockReturnValue(
            new Promise<void>((resolve) => {
                finish = resolve;
            })
        );
        const device = { serial: 'vehicle-1', state: 'device', model: 'A9', usb: '1-1' };
        useAppStore.setState({
            connectedDevice: device,
            currentStep: 'install',
            isRestoreing: true,
        });
        const initial = { ready: true, diagnostic: null, refresh: vi.fn(), inspection: null };
        startup.useStartupInspection.mockReturnValue(initial);
        const view = render(<App />);
        const start = await screen.findByRole('button', { name: 'Start Restore' });
        await waitFor(() => expect(start).toBeEnabled());
        fireEvent.click(start);
        await waitFor(() => expect(useAppStore.getState().installStatus).toBe('running'));
        const progress = screen.getByRole('button', { name: 'Start Restore' });
        act(() => {
            useAppStore.getState().setConnectedDevice(null);
        });
        startup.useStartupInspection.mockReturnValue({ ...initial, ready: false });
        view.rerender(<App />);
        expect(screen.getByRole('button', { name: 'Start Restore' })).toBe(progress);
        expect(progress).toBeDisabled();
        act(() => {
            useAppStore.getState().setConnectedDevice(device);
        });
        startup.useStartupInspection.mockReturnValue({
            ...initial,
            diagnostic: 'residentNoSuchFile',
        });
        view.rerender(<App />);
        expect(screen.queryByText('residentNoSuchFile')).not.toBeInTheDocument();
        expect(screen.getByRole('button', { name: 'Start Restore' })).toBe(progress);
        startup.useStartupInspection.mockReturnValue({
            ...initial,
            inspection: {
                route: 'management',
                deviceSerial: device.serial,
                installerVersion: '1.0.0-beta1',
                installedVersion: '1.0.0-beta1',
                versionRelation: 'equal',
                health: 'recoverable',
                startupMode: 'interface',
                daemonStatus: 'stopped',
                activeGeneration: null,
                lastOperation: null,
                actions: {
                    startupMode: false,
                    restore: true,
                    logs: true,
                    uninstall: true,
                    upgrade: false,
                    injectionAdmission: false,
                },
                diagnostic: 'residentNoSuchFile',
            },
        });
        view.rerender(<App />);
        expect(
            screen.queryByRole('heading', { name: 'Voboost Management' })
        ).not.toBeInTheDocument();
        expect(screen.getByRole('button', { name: 'Start Restore' })).toBe(progress);
        await act(async () => {
            finish();
        });
        expect(useAppStore.getState().installStatus).toBe('success');
        await act(async () => {
            fireEvent.click(screen.getByRole('button', { name: 'Next' }));
        });
        expect(await screen.findByRole('heading', { name: /Restoration complete/i })).toBeVisible();
    });

    it.each(['restore', 'uninstall'] as const)(
        'retains management through %s reboot until authoritative refresh',
        async (action) => {
            let finish!: () => void;
            backend[action === 'restore' ? 'runRestore' : 'runUninstall'].mockReturnValue(
                new Promise<void>((resolve) => {
                    finish = resolve;
                })
            );
            const device = { serial: 'vehicle-1', state: 'device', model: 'A9', usb: '1-1' };
            useAppStore.setState({ connectedDevice: device });
            const inspection = {
                route: 'management' as const,
                deviceSerial: device.serial,
                installerVersion: '1.0.0-beta1',
                installedVersion: '1.0.0-beta1',
                versionRelation: 'equal',
                health: 'healthy',
                startupMode: 'interface',
                daemonStatus: 'running',
                activeGeneration: 'generation-1',
                lastOperation: null,
                actions: {
                    startupMode: true,
                    restore: true,
                    logs: true,
                    uninstall: true,
                    upgrade: false,
                    injectionAdmission: false,
                },
                diagnostic: null,
            };
            const refresh = vi.fn().mockImplementation(async () => {
                startup.useStartupInspection.mockReturnValue({
                    ready: true,
                    diagnostic: null,
                    refresh,
                    inspection:
                        action === 'uninstall'
                            ? {
                                  route: 'absent',
                                  deviceSerial: device.serial,
                                  installerVersion: '1.0.0-beta1',
                              }
                            : inspection,
                });
            });
            startup.useStartupInspection.mockReturnValue({
                ready: true,
                diagnostic: null,
                refresh,
                inspection,
            });
            const view = render(<App />);
            const heading = screen.getByRole('heading', { name: 'Voboost Management' });
            const label = action === 'restore' ? 'Restore' : 'Uninstall';
            fireEvent.click(screen.getByRole('button', { name: label }));
            fireEvent.click(
                within(await screen.findByRole('dialog')).getByRole('button', { name: label })
            );
            await waitFor(() =>
                expect(
                    backend[action === 'restore' ? 'runRestore' : 'runUninstall']
                ).toHaveBeenCalledOnce()
            );
            act(() => {
                useAppStore.getState().setConnectedDevice(null);
            });
            startup.useStartupInspection.mockReturnValue({
                ready: false,
                diagnostic: null,
                refresh,
                inspection: null,
            });
            view.rerender(<App />);
            expect(screen.getByRole('heading', { name: 'Voboost Management' })).toBe(heading);
            expect(screen.getByRole('button', { name: 'Check again' })).toBeDisabled();
            act(() => {
                useAppStore.getState().setConnectedDevice(device);
            });
            const latestRefresh = vi.fn(refresh);
            startup.useStartupInspection.mockReturnValue({
                ready: false,
                diagnostic: null,
                refresh: latestRefresh,
                inspection: null,
            });
            view.rerender(<App />);
            await act(async () => {
                finish();
            });
            expect(latestRefresh).toHaveBeenCalledOnce();
            expect(refresh).toHaveBeenCalledOnce();
            view.rerender(<App />);
            if (action === 'uninstall')
                expect(screen.getByRole('button', { name: 'Continue' })).toBeVisible();
            else expect(screen.getByRole('heading', { name: 'Voboost Management' })).toBe(heading);
        }
    );

    it('retains Restore success when the refreshed startup snapshot commits after the operation promise', async () => {
        let finish!: () => void;
        backend.runRestore.mockReturnValue(
            new Promise<void>((resolve) => {
                finish = resolve;
            })
        );
        const inspection = {
            route: 'management',
            deviceSerial: 'vehicle-1',
            installerVersion: '1.0.0-beta1',
            installedVersion: '1.0.0-beta1',
            versionRelation: 'equal',
            health: 'healthy',
            startupMode: 'interface',
            daemonStatus: 'running',
            activeGeneration: 'generation-1',
            lastOperation: null,
            diagnostic: null,
            actions: {
                startupMode: true,
                restore: true,
                logs: true,
                uninstall: true,
                upgrade: false,
                injectionAdmission: false,
            },
        };
        const refresh = vi.fn().mockResolvedValue(undefined);
        const initial = { ready: true, diagnostic: null, refresh, inspection };
        startup.useStartupInspection.mockReturnValue(initial);
        const view = render(<App />);
        fireEvent.click(screen.getByRole('button', { name: 'Restore' }));
        fireEvent.click(
            within(await screen.findByRole('dialog')).getByRole('button', {
                name: 'Restore',
            })
        );
        await waitFor(() => expect(backend.runRestore).toHaveBeenCalledOnce());
        startup.useStartupInspection.mockReturnValue({
            ...initial,
            ready: false,
            inspection: null,
        });
        view.rerender(<App />);
        // The command settles before React commits refresh's new snapshot.
        await act(async () => {
            finish();
        });
        expect(refresh).toHaveBeenCalledOnce();
        startup.useStartupInspection.mockReturnValue({
            ...initial,
            inspection: {
                ...inspection,
                lastOperation: {
                    operation: 'restore',
                    phase: 'restore-complete',
                    outcome: 'complete',
                },
            },
        });
        view.rerender(<App />);
        expect(
            screen.getByText('Voboost restored.', { selector: '.fui-ToastTitle' })
        ).toBeVisible();
        expect(useAppStore.getState().operationSerial).toBeNull();
    });

    it('shows inspection failure outside the wizard and wires only explicit retry', () => {
        const refresh = vi.fn();
        startup.useStartupInspection.mockReturnValue({
            ready: true,
            diagnostic: 'ADB authorization was not granted',
            refresh,
            inspection: null,
        });

        render(<App />);

        expect(screen.getByText('ADB authorization was not granted')).toBeVisible();
        fireEvent.click(screen.getByRole('button', { name: 'Check again' }));
        expect(refresh).toHaveBeenCalledOnce();
        expect(screen.queryByText('Continue')).not.toBeInTheDocument();
    });

    it('renders Current Operation without rendering Welcome or the license', () => {
        startup.useStartupInspection.mockReturnValue({
            ready: true,
            diagnostic: null,
            refresh: vi.fn(),
            inspection: {
                route: 'current-operation',
                deviceSerial: 'vehicle-1',
                installerVersion: '1.0.0',
                operation: {
                    operation: 'restore',
                    transactionId: '11'.repeat(32),
                    bootId: '01234567-89ab-cdef-0123-456789abcdef',
                    rebootCount: 1,
                    statusSequence: 15,
                    phase: 'restore-runtime-apply',
                    outcome: 'running',
                    errorCode: null,
                    errorMessage: null,
                    retryAvailable: false,
                },
            },
        });

        render(<App />);

        expect(screen.getByRole('heading', { name: 'Current operation' })).toBeVisible();
        expect(screen.getByText('restore-runtime-apply')).toBeVisible();
        expect(screen.queryByText('Continue')).not.toBeInTheDocument();
        expect(screen.queryByText('License Agreement')).not.toBeInTheDocument();
    });

    it('renders the full installed management facts and only backend-authorized actions', () => {
        const inspection: Extract<StartupInspection, { route: 'management' }> = {
            route: 'management',
            deviceSerial: 'vehicle-1',
            installerVersion: '1.0.0',
            installedVersion: '0.9.0',
            versionRelation: 'newer',
            health: 'healthy',
            startupMode: 'hidden',
            daemonStatus: 'running',
            activeGeneration: 'generation-0007',
            lastOperation: {
                operation: 'restore',
                phase: 'restore-complete',
                outcome: 'complete',
            },
            actions: {
                startupMode: true,
                restore: true,
                logs: true,
                uninstall: true,
                upgrade: true,
                injectionAdmission: false,
            },
            diagnostic: null,
        };

        render(
            <FluentProvider theme={webLightTheme}>
                <ManagementScreen inspection={inspection} onRefresh={vi.fn()} />
            </FluentProvider>
        );

        expect(screen.getByRole('heading', { name: 'Voboost Management' })).toBeVisible();
        expect(screen.getByText('vehicle-1')).toBeVisible();
        expect(screen.getByText('0.9.0')).toBeVisible();
        expect(screen.getByText('1.0.0')).toBeVisible();
        expect(screen.getByText('generation-0007')).not.toBeVisible();
        fireEvent.click(screen.getByText('Technical details'));
        expect(screen.getByText('generation-0007')).toBeVisible();
        expect(screen.getByRole('button', { name: 'Restore' })).toBeEnabled();
        expect(screen.getByRole('button', { name: 'Download logs' })).toBeEnabled();
        expect(screen.getByRole('button', { name: 'Uninstall' })).toBeEnabled();
        expect(screen.queryByRole('button', { name: 'Upgrade' })).not.toBeInTheDocument();
        expect(screen.queryByText('License Agreement')).not.toBeInTheDocument();
    });

    it('routes an installed product through App without constructing the wizard', () => {
        startup.useStartupInspection.mockReturnValue({
            ready: true,
            diagnostic: null,
            refresh: vi.fn(),
            inspection: {
                route: 'management',
                deviceSerial: 'vehicle-1',
                installerVersion: '1.0.0-beta1',
                installedVersion: '1.0.0-beta1',
                versionRelation: 'equal',
                health: 'healthy',
                startupMode: 'interface',
                daemonStatus: 'running',
                activeGeneration: 'generation-0001',
                lastOperation: null,
                actions: {
                    startupMode: true,
                    restore: false,
                    logs: true,
                    uninstall: true,
                    upgrade: false,
                    injectionAdmission: false,
                },
                diagnostic: null,
            },
        });

        render(<App />);

        expect(screen.getByRole('heading', { name: 'Voboost Management' })).toBeVisible();
        expect(screen.queryByText('Continue')).not.toBeInTheDocument();
        expect(screen.queryByText('License Agreement')).not.toBeInTheDocument();
    });

    it('reinspects authoritative installed state after native completion readiness failure', () => {
        const refresh = vi.fn().mockResolvedValue(undefined);
        startup.useStartupInspection.mockReturnValue({
            ready: true,
            diagnostic: null,
            refresh,
            inspection: null,
        });
        useAppStore.setState({
            error: 'device operation completed, but readiness was not confirmed: daemon status is stopped',
        });

        render(<App />);

        expect(refresh).toHaveBeenCalledOnce();
        expect(
            screen.getByText(
                'device operation completed, but readiness was not confirmed: daemon status is stopped'
            )
        ).toBeVisible();
        expect(screen.queryByText('Continue')).not.toBeInTheDocument();
        expect(screen.queryByText('Installation Complete')).not.toBeInTheDocument();
    });

    it('checks a pending instrument cluster again without offering a new installation', () => {
        const refresh = vi.fn().mockResolvedValue(undefined);
        const initial = { ready: true, diagnostic: null, refresh };
        const pending: Extract<StartupInspection, { route: 'cluster-install-pending' }> = {
            route: 'cluster-install-pending',
            deviceSerial: 'vehicle-1',
            installerVersion: '1.0.0-beta1',
            diagnostic: null,
        };
        startup.useStartupInspection.mockReturnValue({ ...initial, inspection: pending });

        const view = render(<App />);

        expect(
            screen.getByRole('heading', { name: 'Instrument cluster setup pending' })
        ).toBeVisible();
        expect(screen.getByText('Android installation is complete.')).toBeVisible();
        expect(
            screen.queryByRole('heading', { name: 'Voboost Management' })
        ).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: 'Continue' })).not.toBeInTheDocument();
        fireEvent.click(screen.getByRole('button', { name: 'Check again' }));
        expect(refresh).toHaveBeenCalledOnce();

        const installed: Extract<StartupInspection, { route: 'management' }> = {
            route: 'management',
            deviceSerial: 'vehicle-1',
            installerVersion: '1.0.0-beta1',
            installedVersion: '1.0.0-beta1',
            versionRelation: 'equal',
            contentRelation: 'same',
            health: 'healthy',
            startupMode: 'interface',
            daemonStatus: 'running',
            activeGeneration: null,
            lastOperation: null,
            actions: {
                startupMode: true,
                restore: true,
                logs: true,
                uninstall: true,
                upgrade: false,
                injectionAdmission: false,
            },
            diagnostic: null,
        };
        startup.useStartupInspection.mockReturnValue({ ...initial, inspection: installed });
        view.rerender(<App />);
        expect(screen.getByRole('heading', { name: 'Voboost Management' })).toBeVisible();
    });

    it('constructs the installation wizard only for a verified absent product', () => {
        startup.useStartupInspection.mockReturnValue({
            ready: true,
            diagnostic: null,
            refresh: vi.fn(),
            inspection: {
                route: 'absent',
                deviceSerial: 'vehicle-1',
                installerVersion: '1.0.0-beta1',
            },
        });

        render(<App />);

        expect(screen.getByRole('heading', { name: 'Voboost for your Voyah' })).toBeVisible();
        expect(screen.getByRole('button', { name: 'Continue' })).toBeEnabled();
    });

    it('keeps an unknown installed state outside the installation wizard', () => {
        startup.useStartupInspection.mockReturnValue({
            ready: true,
            diagnostic: null,
            refresh: vi.fn(),
            inspection: {
                route: 'unknown',
                deviceSerial: 'vehicle-1',
                installerVersion: '1.0.0',
                diagnostic: 'status authority is temporarily unavailable',
                logsAvailable: true,
            },
        });

        render(<App />);

        expect(screen.getByRole('heading', { name: 'Could not check the vehicle' })).toBeVisible();
        expect(screen.getByRole('button', { name: 'Check again' })).toBeEnabled();
        expect(screen.getByRole('button', { name: 'Download logs' })).toBeEnabled();
        expect(screen.queryByText('Continue')).not.toBeInTheDocument();
    });

    it('does not promise Retry for a failed app-owned update', () => {
        startup.useStartupInspection.mockReturnValue({
            ready: true,
            diagnostic: null,
            refresh: vi.fn(),
            inspection: {
                route: 'current-operation',
                deviceSerial: 'vehicle-1',
                installerVersion: '1.0.0',
                operation: {
                    operation: 'update',
                    transactionId: '22'.repeat(32),
                    bootId: '01234567-89ab-cdef-0123-456789abcdef',
                    rebootCount: 0,
                    statusSequence: 3,
                    phase: 'update-prepare',
                    outcome: 'failed',
                    errorCode: 'update-failed',
                    errorMessage: 'candidate rejected',
                    retryAvailable: false,
                },
            },
        });

        render(<App />);

        expect(screen.queryByRole('button', { name: 'Retry' })).not.toBeInTheDocument();
        expect(screen.getByText(/cannot be retried from the computer/i)).toBeVisible();
    });

    it('keeps diagnostics available while disabling product actions for an unrecoverable installation', () => {
        const inspection: Extract<StartupInspection, { route: 'management' }> = {
            route: 'management',
            deviceSerial: 'vehicle-1',
            installerVersion: '1.0.0',
            installedVersion: '0.9.0',
            versionRelation: 'newer',
            health: 'unrecoverable',
            startupMode: 'none',
            daemonStatus: 'unavailable',
            activeGeneration: null,
            lastOperation: null,
            actions: {
                startupMode: false,
                restore: false,
                logs: false,
                uninstall: false,
                upgrade: false,
                injectionAdmission: false,
            },
            diagnostic: 'installed recovery authority is invalid',
        };

        render(
            <FluentProvider theme={webLightTheme}>
                <ManagementScreen inspection={inspection} onRefresh={vi.fn()} />
            </FluentProvider>
        );

        expect(screen.getByRole('button', { name: 'Download logs' })).toBeEnabled();
        expect(screen.getByRole('button', { name: 'Restore' })).toBeDisabled();
        expect(screen.getByRole('button', { name: 'Uninstall' })).toBeDisabled();
        expect(screen.queryByRole('button', { name: 'Upgrade' })).not.toBeInTheDocument();
    });
});
