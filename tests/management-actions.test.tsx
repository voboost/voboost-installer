// @vitest-environment jsdom

import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { FluentProvider, webLightTheme } from '@fluentui/react-components';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useAppStore } from '../src/store';
import i18n from '../src/i18n';
import { ManagementScreen } from '../src/screens/ManagementScreen';
import type { StartupInspection } from '../src/types/management';

const services = vi.hoisted(() => ({
    downloadLogs: vi.fn(),
    requestAppExit: vi.fn(),
    runDeviceUpdate: vi.fn(),
    runRestore: vi.fn(),
    runUninstall: vi.fn(),
    setStartupMode: vi.fn(),
}));

vi.mock('../src/services/adb', () => ({
    runDeviceUpdate: services.runDeviceUpdate,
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
        upgrade: false,
        injectionAdmission: false,
    },
    diagnostic: 'stock firmware identity changed',
};

function renderManagement(onRefresh = vi.fn().mockResolvedValue(undefined)) {
    render(
        <FluentProvider theme={webLightTheme}>
            <ManagementScreen inspection={inspection} onRefresh={onRefresh} />
        </FluentProvider>
    );
    return onRefresh;
}

describe('ManagementScreen operations', () => {
    beforeEach(async () => {
        vi.resetAllMocks();
        useAppStore.getState().reset();
        services.downloadLogs.mockResolvedValue({
            path: '/tmp/voboost-logs.tar.xz',
            completeness: 'complete',
            issues: [],
            installerLogPath: null,
        });
        services.requestAppExit.mockResolvedValue(undefined);
        services.runDeviceUpdate.mockResolvedValue(undefined);
        services.runRestore.mockResolvedValue(undefined);
        services.runUninstall.mockResolvedValue(undefined);
        services.setStartupMode.mockResolvedValue(undefined);
        await i18n.changeLanguage('en');
    });

    afterEach(cleanup);

    it('opens the reinstall wizard when an update is unavailable for different content at the same version', () => {
        render(
            <FluentProvider theme={webLightTheme}>
                <ManagementScreen
                    inspection={{
                        ...inspection,
                        health: 'healthy',
                        installedVersion: inspection.installerVersion,
                        versionRelation: 'equal',
                        contentRelation: 'different',
                    }}
                    onRefresh={vi.fn()}
                />
            </FluentProvider>
        );
        fireEvent.click(screen.getByRole('button', { name: 'Reinstall' }));
        expect(useAppStore.getState()).toMatchObject({
            reinstallSerial: 'vehicle-1',
            currentStep: 'connection',
            isUninstalling: false,
            isRestoreing: false,
        });
        expect(services.runUninstall).not.toHaveBeenCalled();
        expect(services.runRestore).not.toHaveBeenCalled();
    });

    it('names a paused installation as held and adds no injection control', () => {
        render(
            <FluentProvider theme={webLightTheme}>
                <ManagementScreen
                    inspection={{
                        ...inspection,
                        health: 'paused',
                        diagnostic: null,
                        actions: { ...inspection.actions, injectionAdmission: true },
                    }}
                    onRefresh={vi.fn()}
                />
            </FluentProvider>
        );
        expect(screen.getByText('Injection paused')).toBeTruthy();
        expect(screen.queryByText('Needs restoration')).toBeNull();
        // Pause and resume are operator CLI commands; the screen only reports the state.
        expect(screen.queryByRole('button', { name: /injection|pause|resume/i })).toBeNull();
    });

    it('updates the selected device in place without starting reinstall', async () => {
        const onRefresh = vi.fn().mockResolvedValue(undefined);
        render(
            <FluentProvider theme={webLightTheme}>
                <ManagementScreen
                    inspection={{
                        ...inspection,
                        health: 'healthy',
                        installedVersion: inspection.installerVersion,
                        versionRelation: 'equal',
                        contentRelation: 'different',
                        actions: { ...inspection.actions, upgrade: true },
                    }}
                    onRefresh={onRefresh}
                />
            </FluentProvider>
        );

        expect(screen.queryByRole('button', { name: 'Reinstall' })).toBeNull();
        fireEvent.click(screen.getByRole('button', { name: 'Update' }));
        await waitFor(() =>
            expect(services.runDeviceUpdate).toHaveBeenCalledExactlyOnceWith('vehicle-1')
        );
        await waitFor(() => expect(onRefresh).toHaveBeenCalledOnce());
        expect(useAppStore.getState().reinstallSerial).toBeNull();
        expect(services.runUninstall).not.toHaveBeenCalled();
    });

    it.each(['same', 'unknown'] as const)(
        'does not offer reinstall for %s content at an equal version',
        (contentRelation) => {
            render(
                <FluentProvider theme={webLightTheme}>
                    <ManagementScreen
                        inspection={{
                            ...inspection,
                            health: 'healthy',
                            installedVersion: inspection.installerVersion,
                            versionRelation: 'equal',
                            contentRelation,
                        }}
                        onRefresh={vi.fn()}
                    />
                </FluentProvider>
            );
            expect(screen.queryByRole('button', { name: 'Reinstall' })).toBeNull();
        }
    );

    it.each(['same', 'different'] as const)(
        'offers repair reinstall for degraded %s content at the same version',
        (contentRelation) => {
            render(
                <FluentProvider theme={webLightTheme}>
                    <ManagementScreen
                        inspection={{
                            ...inspection,
                            health: 'degraded',
                            installedVersion: inspection.installerVersion,
                            versionRelation: 'equal',
                            contentRelation,
                            actions: { ...inspection.actions, upgrade: false },
                        }}
                        onRefresh={vi.fn()}
                    />
                </FluentProvider>
            );
            fireEvent.click(screen.getByRole('button', { name: 'Reinstall' }));
            expect(useAppStore.getState()).toMatchObject({
                reinstallSerial: 'vehicle-1',
                currentStep: 'connection',
            });
            expect(services.runUninstall).not.toHaveBeenCalled();
            expect(services.runRestore).not.toHaveBeenCalled();
        }
    );

    it('revokes a pending reinstall when the selected machine changes', () => {
        useAppStore.setState({ reinstallSerial: 'vehicle-1' });
        useAppStore.getState().setConnectedDevice({ serial: 'vehicle-2', state: 'device' });
        expect(useAppStore.getState().reinstallSerial).toBeNull();
    });

    it('changes only the selected startup mode and refreshes the installed state', async () => {
        const onRefresh = renderManagement();
        const content = document.querySelector('.management-screen__content')!;
        const originalChildren = Array.from(content.children);
        const dropdown = screen.getByRole('button', { name: 'Startup mode' });

        fireEvent.click(dropdown);
        fireEvent.click(
            await screen.findByRole('menuitem', { name: i18n.t('management.modes.none') })
        );
        fireEvent.click(screen.getByRole('button', { name: 'Apply mode' }));

        await waitFor(() =>
            expect(services.setStartupMode).toHaveBeenCalledWith('vehicle-1', 'none')
        );
        await waitFor(() => expect(onRefresh).toHaveBeenCalledOnce());
        expect(
            screen.getByText(i18n.t('management.results.mode'), { selector: '.fui-ToastTitle' })
        ).toBeVisible();
        const toast = screen
            .getByText(i18n.t('management.results.mode'), { selector: '.fui-ToastTitle' })
            .closest('[data-operation-result="success"]');
        expect(toast).toHaveClass('fui-Toast');
        expect(toast?.closest('.management-screen')).toBeNull();
        expect(Array.from(content.children)).toEqual(originalChildren);
        expect(
            screen.getByText('stock firmware identity changed').closest('.management-screen')
        ).not.toBeNull();
    });

    it('downloads logs without refreshing or changing device state', async () => {
        const onRefresh = renderManagement();

        fireEvent.click(screen.getByRole('button', { name: 'Download logs' }));

        await waitFor(() => expect(services.downloadLogs).toHaveBeenCalledWith('vehicle-1'));
        expect(
            screen.getByText(i18n.t('logs.saved', { path: '/tmp/voboost-logs.tar.xz' }), {
                selector: '.fui-ToastTitle',
            })
        ).toBeVisible();
        expect(onRefresh).not.toHaveBeenCalled();
    });

    it.each([
        ['partial', 'warning', 'logs.partial'],
        ['failed', 'error', 'logs.failedDevice'],
    ] as const)(
        'shows a %s diagnostics archive with the affected source',
        async (completeness, intent, key) => {
            const path = '/tmp/voboost-partial.tar.xz';
            const installerLogPath = '/tmp/voboost-installer.jsonl';
            const reason = 'install-progress (permission-denied)';
            services.downloadLogs.mockResolvedValue({
                path,
                completeness,
                issues: [reason],
                installerLogPath,
            });
            const onRefresh = renderManagement();

            fireEvent.click(screen.getByRole('button', { name: 'Download logs' }));

            const toast = await screen.findByText(i18n.t(key, { path, reason, installerLogPath }), {
                selector: '.fui-ToastTitle',
            });
            expect(toast.closest(`[data-operation-result="${intent}"]`)).not.toBeNull();
            expect(onRefresh).not.toHaveBeenCalled();
        }
    );

    it('does not claim that a cancelled log destination was saved', async () => {
        services.downloadLogs.mockResolvedValue(null);
        renderManagement();

        fireEvent.click(screen.getByRole('button', { name: 'Download logs' }));

        await waitFor(() => expect(services.downloadLogs).toHaveBeenCalledOnce());
        expect(screen.queryByText(/Logs saved/u)).not.toBeInTheDocument();
    });

    it('confirms restore, waits for the backend, and then refreshes', async () => {
        const onRefresh = renderManagement();
        fireEvent.click(screen.getByRole('button', { name: i18n.t('common.restore') }));
        const dialog = await screen.findByRole('dialog');

        fireEvent.click(within(dialog).getByRole('button', { name: i18n.t('common.restore') }));

        await waitFor(() => expect(services.runRestore).toHaveBeenCalledWith('vehicle-1'));
        await waitFor(() => expect(onRefresh).toHaveBeenCalledOnce());
        expect(
            screen.getByText(i18n.t('management.results.restore'), {
                selector: '.fui-ToastTitle',
            })
        ).toBeVisible();
    });

    it('closes confirmation without starting a destructive operation', async () => {
        renderManagement();
        fireEvent.click(screen.getByRole('button', { name: 'Uninstall' }));
        const dialog = await screen.findByRole('dialog');
        const cancel = within(dialog).getByRole('button', { name: 'Cancel' });
        expect(cancel).toHaveClass('fui-Button');
        fireEvent.click(cancel);
        await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
        expect(services.runUninstall).not.toHaveBeenCalled();
    });

    it.each(['common.restore', 'common.uninstall'])(
        'closes %s confirmation with a native DOM click and permits reopening',
        async (key) => {
            const name = i18n.t(key);
            // jsdom has no layout. Tabster requires a visible document and laid-out buttons.
            const bodyLayout = vi
                .spyOn(document.body, 'getBoundingClientRect')
                .mockReturnValue(new DOMRect(0, 0, window.innerWidth, window.innerHeight));
            const buttonLayout = vi
                .spyOn(HTMLButtonElement.prototype, 'offsetParent', 'get')
                .mockImplementation(function (this: HTMLButtonElement) {
                    return this.closest('[role="dialog"]');
                });

            try {
                renderManagement();
                for (let attempt = 0; attempt < 2; attempt += 1) {
                    const trigger = await screen.findByRole('button', { name });
                    act(() => trigger.click());
                    const cancel = await waitFor(() => {
                        const dialog = screen.getByRole('dialog');
                        const button = within(dialog).getByRole('button', { name: 'Cancel' });
                        expect(button).toHaveFocus();
                        return button;
                    });
                    expect(cancel).not.toBeDisabled();
                    act(() => cancel.click());
                    await waitFor(() =>
                        expect(
                            screen.queryByRole('dialog', { hidden: true })
                        ).not.toBeInTheDocument()
                    );
                }
                expect(services.runRestore).not.toHaveBeenCalled();
                expect(services.runUninstall).not.toHaveBeenCalled();
            } finally {
                buttonLayout.mockRestore();
                bodyLayout.mockRestore();
            }
        }
    );

    it('confirms uninstall and observes the post-operation refresh', async () => {
        const onRefresh = renderManagement();
        fireEvent.click(screen.getByRole('button', { name: 'Uninstall' }));
        const dialog = await screen.findByRole('dialog');

        fireEvent.click(within(dialog).getByRole('button', { name: 'Uninstall' }));

        await waitFor(() => expect(services.runUninstall).toHaveBeenCalledWith('vehicle-1'));
        await waitFor(() => expect(onRefresh).toHaveBeenCalledOnce());
        expect(
            screen.getByText(i18n.t('management.results.uninstall'), {
                selector: '.fui-ToastTitle',
            })
        ).toBeVisible();
    });

    it('keeps a backend failure visible and does not report success', async () => {
        services.setStartupMode.mockRejectedValue('daemon rejected startup mode');
        const onRefresh = renderManagement();
        fireEvent.click(screen.getByRole('button', { name: 'Startup mode' }));
        fireEvent.click(
            await screen.findByRole('menuitem', { name: i18n.t('management.modes.interface') })
        );

        fireEvent.click(screen.getByRole('button', { name: 'Apply mode' }));

        expect(
            await screen.findByText('daemon rejected startup mode', { selector: '.fui-ToastTitle' })
        ).toBeVisible();
        const toast = screen
            .getByText('daemon rejected startup mode', { selector: '.fui-ToastTitle' })
            .closest('[data-operation-result="error"]');
        expect(toast).toHaveClass('fui-Toast');
        expect(toast?.closest('.management-screen')).toBeNull();
        expect(onRefresh).not.toHaveBeenCalled();
        fireEvent.click(within(toast as HTMLElement).getByRole('button', { name: 'Close' }));
        await waitFor(() =>
            expect(document.querySelector('[data-operation-result="error"]')).toBeNull()
        );
    });

    it('keeps a reboot failure visible after toggling Log', async () => {
        let fail!: (error: Error) => void;
        services.runRestore.mockReturnValue(
            new Promise<void>((_, reject) => {
                fail = reject;
            })
        );
        renderManagement();
        fireEvent.click(screen.getByRole('button', { name: i18n.t('common.restore') }));
        fireEvent.click(
            within(await screen.findByRole('dialog')).getByRole('button', {
                name: i18n.t('common.restore'),
            })
        );
        act(() => {
            useAppStore.getState().setConnectedDevice(null);
        });
        await act(async () => {
            fail(new Error('readiness failed after reboot'));
        });
        expect(
            screen.getByText('readiness failed after reboot', { selector: '.fui-ToastTitle' })
        ).toBeVisible();
        fireEvent.click(screen.getByRole('button', { name: 'Log', exact: true }));
        fireEvent.click(screen.getByRole('button', { name: 'Log', exact: true }));
        expect(
            screen.getByText('readiness failed after reboot', { selector: '.fui-ToastTitle' })
        ).toBeVisible();
        expect(useAppStore.getState().installStatus).toBe('error');
    });

    it.each(['device-switch', 'reset'] as const)(
        'drops a management terminal result after %s',
        async (change) => {
            let finish!: () => void;
            services.runRestore.mockReturnValue(
                new Promise<void>((resolve) => {
                    finish = resolve;
                })
            );
            const onRefresh = renderManagement();
            fireEvent.click(screen.getByRole('button', { name: i18n.t('common.restore') }));
            fireEvent.click(
                within(await screen.findByRole('dialog')).getByRole('button', {
                    name: i18n.t('common.restore'),
                })
            );
            act(() => {
                if (change === 'reset') useAppStore.getState().reset();
                else {
                    useAppStore.getState().setConnectedDevice(null);
                    useAppStore.getState().setConnectedDevice({
                        serial: 'vehicle-B',
                        state: 'device',
                        model: 'B',
                        usb: '1-2',
                    });
                    useAppStore.getState().setConnectedDevice({
                        serial: 'vehicle-1',
                        state: 'device',
                        model: 'A',
                        usb: '1-1',
                    });
                }
            });
            await act(async () => {
                finish();
            });
            expect(onRefresh).not.toHaveBeenCalled();
            expect(
                screen.queryByText(i18n.t('management.results.restore'), {
                    selector: '.fui-ToastTitle',
                })
            ).not.toBeInTheDocument();
            expect(useAppStore.getState().installStatus).not.toBe('success');
        }
    );

    it('keeps exit and explicit inspection refresh as separate host actions', async () => {
        const onRefresh = renderManagement();

        fireEvent.click(screen.getByRole('button', { name: 'Exit' }));
        fireEvent.click(screen.getByRole('button', { name: i18n.t('inspection.retry') }));

        expect(services.requestAppExit).toHaveBeenCalledOnce();
        expect(onRefresh).toHaveBeenCalledOnce();
    });
});
