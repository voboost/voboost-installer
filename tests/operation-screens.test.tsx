// @vitest-environment jsdom

import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { FluentProvider, webLightTheme } from '@fluentui/react-components';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import i18n from '../src/i18n';
import { useAppStore } from '../src/store';
import { CurrentOperationScreen } from '../src/screens/CurrentOperationScreen';
import { StartupScreen } from '../src/screens/StartupScreen';
import { UnknownInstallationScreen } from '../src/screens/UnknownInstallationScreen';
import type { StartupInspection } from '../src/types/management';

const services = vi.hoisted(() => ({
    downloadLogs: vi.fn(),
    requestAppExit: vi.fn(),
    retryCurrentOperation: vi.fn(),
}));

vi.mock('../src/services/logs', () => ({ downloadLogs: services.downloadLogs }));
vi.mock('../src/services/management', () => ({
    retryCurrentOperation: services.retryCurrentOperation,
}));
vi.mock('../src/services/platform', () => ({ requestAppExit: services.requestAppExit }));

function provider(content: React.ReactNode) {
    return <FluentProvider theme={webLightTheme}>{content}</FluentProvider>;
}

const failedOperation: Extract<StartupInspection, { route: 'current-operation' }> = {
    route: 'current-operation',
    deviceSerial: 'vehicle-1',
    installerVersion: '1.0.0-beta1',
    operation: {
        operation: 'restore',
        transactionId: '11'.repeat(32),
        bootId: '01234567-89ab-cdef-0123-456789abcdef',
        rebootCount: 1,
        statusSequence: 15,
        phase: 'restore-runtime-apply',
        outcome: 'failed',
        errorCode: 'restore-failed',
        errorMessage: 'policy identity changed',
        retryAvailable: true,
    },
};

describe('operation and diagnostic screens', () => {
    beforeEach(async () => {
        vi.resetAllMocks();
        useAppStore.getState().reset();
        services.downloadLogs.mockResolvedValue({
            path: '/tmp/logs.tar.xz',
            completeness: 'complete',
            issues: [],
            installerLogPath: null,
        });
        services.requestAppExit.mockResolvedValue(undefined);
        services.retryCurrentOperation.mockResolvedValue(undefined);
        await i18n.changeLanguage('en');
    });

    afterEach(() => {
        cleanup();
        vi.useRealTimers();
    });

    it.each(['startup', 'unknown'] as const)(
        'can close a previously opened log on the %s route and keeps copy available',
        (route) => {
            useAppStore.setState({ showGlobalLog: true });
            render(
                provider(
                    route === 'startup' ? (
                        <StartupScreen />
                    ) : (
                        <UnknownInstallationScreen
                            inspection={{
                                route: 'unknown',
                                deviceSerial: 'vehicle-2',
                                installerVersion: '1.0.0-beta1',
                                diagnostic: 'installed manifest is unavailable',
                                logsAvailable: true,
                            }}
                            onRetry={vi.fn()}
                        />
                    )
                )
            );
            expect(screen.getByRole('textbox', { name: i18n.t('common.log') })).toBeVisible();
            expect(screen.getByRole('button', { name: i18n.t('common.copyLog') })).toBeVisible();
            fireEvent.click(screen.getByRole('button', { name: i18n.t('common.log') }));
            expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
            expect(
                screen.getByText(
                    route === 'startup'
                        ? i18n.t('inspection.checking')
                        : 'installed manifest is unavailable'
                )
            ).toBeVisible();
            expect(screen.getByRole('button', { name: i18n.t('common.copyLog') })).toBeVisible();
        }
    );

    it('retries only the same failed operation and refreshes after acceptance', async () => {
        const onRefresh = vi.fn().mockResolvedValue(undefined);
        render(
            provider(<CurrentOperationScreen inspection={failedOperation} onRefresh={onRefresh} />)
        );

        fireEvent.click(screen.getByRole('button', { name: 'Retry' }));

        await waitFor(() =>
            expect(services.retryCurrentOperation).toHaveBeenCalledWith(
                'vehicle-1',
                'restore',
                failedOperation.operation.transactionId,
                failedOperation.operation.statusSequence
            )
        );
        expect(onRefresh).toHaveBeenCalledOnce();
        expect(screen.getByText(/restore-failed: policy identity changed/u)).toBeVisible();
    });

    it('keeps partial uninstall cleanup visible until the user checks again', async () => {
        const inspection: typeof failedOperation = {
            ...failedOperation,
            operation: { ...failedOperation.operation, operation: 'uninstall' },
        };
        const onRefresh = vi.fn().mockResolvedValue(undefined);
        services.retryCurrentOperation.mockResolvedValue({ state: 'partial' });
        render(provider(<CurrentOperationScreen inspection={inspection} onRefresh={onRefresh} />));

        fireEvent.click(screen.getByRole('button', { name: 'Retry' }));

        expect(await screen.findByText(i18n.t('uninstall.partial'))).toBeVisible();
        expect(onRefresh).not.toHaveBeenCalled();

        fireEvent.click(screen.getByRole('button', { name: 'Check again' }));
        await waitFor(() => expect(onRefresh).toHaveBeenCalledOnce());
    });

    it('shows retry failure without replacing the current operation facts', async () => {
        services.retryCurrentOperation.mockRejectedValue(new Error('retry was not admitted'));
        render(
            provider(<CurrentOperationScreen inspection={failedOperation} onRefresh={vi.fn()} />)
        );

        fireEvent.click(screen.getByRole('button', { name: 'Retry' }));

        expect(await screen.findByText('retry was not admitted')).toBeVisible();
        expect(screen.getByText('restore-runtime-apply')).toBeVisible();
    });

    it('polls a running operation and cancels the next poll after unmount', async () => {
        vi.useFakeTimers();
        const onRefresh = vi.fn().mockResolvedValue(undefined);
        const running: Extract<StartupInspection, { route: 'current-operation' }> = {
            ...failedOperation,
            operation: {
                ...failedOperation.operation,
                outcome: 'running',
                errorCode: null,
                errorMessage: null,
                retryAvailable: false,
            },
        };
        const view = render(
            provider(<CurrentOperationScreen inspection={running} onRefresh={onRefresh} />)
        );

        await act(async () => vi.advanceTimersByTimeAsync(1500));
        expect(onRefresh).toHaveBeenCalledOnce();
        view.unmount();
        await act(async () => vi.advanceTimersByTimeAsync(3000));
        expect(onRefresh).toHaveBeenCalledOnce();
    });

    it('downloads diagnostics from an unknown installation and preserves failures', async () => {
        const inspection: Extract<StartupInspection, { route: 'unknown' }> = {
            route: 'unknown',
            deviceSerial: 'vehicle-2',
            installerVersion: '1.0.0-beta1',
            diagnostic: 'installed manifest is unavailable',
            logsAvailable: false,
        };
        const onRetry = vi.fn().mockResolvedValue(undefined);
        const view = render(
            provider(<UnknownInstallationScreen inspection={inspection} onRetry={onRetry} />)
        );

        fireEvent.click(screen.getByRole('button', { name: 'Download logs' }));
        expect(await screen.findByText('Logs saved to /tmp/logs.tar.xz')).toBeVisible();
        fireEvent.click(screen.getByRole('button', { name: 'Check again' }));
        expect(onRetry).toHaveBeenCalledOnce();

        view.unmount();
        services.downloadLogs.mockRejectedValue('log authority unavailable');
        render(provider(<UnknownInstallationScreen inspection={inspection} onRetry={onRetry} />));
        fireEvent.click(screen.getByRole('button', { name: 'Download logs' }));
        expect(await screen.findByText('log authority unavailable')).toBeVisible();
    });

    it('shows startup progress, then exposes only retry and exit for inspection failure', () => {
        const onRetry = vi.fn();
        const view = render(provider(<StartupScreen />));
        expect(screen.getByText('Checking the connected vehicle…')).toBeVisible();
        expect(screen.queryByRole('button', { name: 'Check again' })).not.toBeInTheDocument();

        view.rerender(
            provider(<StartupScreen diagnostic="ADB authorization denied" onRetry={onRetry} />)
        );
        fireEvent.click(screen.getByRole('button', { name: 'Exit' }));
        fireEvent.click(screen.getByRole('button', { name: 'Check again' }));
        expect(services.requestAppExit).toHaveBeenCalledOnce();
        expect(onRetry).toHaveBeenCalledOnce();
        expect(screen.getByText('ADB authorization denied')).toBeVisible();
    });
});
