import { useCallback, useEffect, useRef, useState } from 'react';
import { runDeviceInstall, runRestore, runUninstall } from '../services/adb';
import { useAppStore } from '../store';
import type { UIInstallStep } from '../store/types';

const operationLabels = {
    install: { en: 'Install Voboost', ru: 'Установка Voboost' },
    restore: { en: 'Restore Voboost', ru: 'Восстановление Voboost' },
    uninstall: { en: 'Remove Voboost', ru: 'Удаление Voboost' },
} as const;

export function useInstall() {
    const store = useAppStore();
    const [activeEpoch, setActiveEpoch] = useState<number | null>(null);
    const isInstalling = activeEpoch !== null && activeEpoch === store.operationEpoch;
    const mounted = useRef(true);
    useEffect(() => {
        mounted.current = true;
        return () => {
            mounted.current = false;
        };
    }, []);

    const operation = store.isUninstalling
        ? 'uninstall'
        : store.isRestoreing
          ? 'restore'
          : 'install';
    const initializeInstall = useCallback(async () => {
        const state = useAppStore.getState();
        if (!state.connectedDevice) {
            store.setError('No connected device selected.');
            return false;
        }
        const step: UIInstallStep = {
            id: operation,
            executionKey: `device:${operation}`,
            label: operationLabels[operation][store.language],
            status: 'pending',
        };
        store.setInstallSteps([step]);
        store.setCurrentInstallStep(0);
        useAppStore.setState({
            installStatus: 'idle',
            milestone: null,
            milestoneHistory: [],
            operationSerial: null,
            operationOrigin: null,
            operationInspection: null,
            operationEpoch: state.operationEpoch + 1,
        });
        return true;
    }, [operation, store]);

    const startInstall = useCallback(async () => {
        const state = useAppStore.getState();
        if (
            isInstalling ||
            state.installStatus === 'running' ||
            !state.connectedDevice ||
            !mounted.current
        )
            return;
        const epoch = state.operationEpoch + 1;
        setActiveEpoch(epoch);
        useAppStore.setState({
            milestone: 'prepare',
            milestoneHistory: ['prepare'],
            installStatus: 'running',
            operationSerial: state.connectedDevice.serial,
            operationOrigin: 'wizard',
            operationInspection: null,
            operationEpoch: epoch,
        });
        store.setError(null);
        store.setInstallSteps(
            store.installSteps.map((step) => ({
                ...step,
                status: 'running',
                errorMessage: undefined,
            }))
        );
        const operationSerial = state.connectedDevice.serial;
        const stillOwnsTerminal = () =>
            mounted.current &&
            useAppStore.getState().operationEpoch === epoch &&
            useAppStore.getState().operationSerial === operationSerial &&
            (!useAppStore.getState().connectedDevice ||
                useAppStore.getState().connectedDevice?.serial === operationSerial);
        try {
            let partialRemoval = false;
            if (operation === 'install') {
                await runDeviceInstall(operationSerial, state.reinstallSerial === operationSerial);
            } else if (operation === 'restore') {
                await runRestore(operationSerial);
            } else {
                const outcome = await runUninstall(operationSerial);
                partialRemoval = outcome?.state === 'partial';
            }
            if (!stillOwnsTerminal()) return;
            store.setInstallSteps(
                store.installSteps.map((step) => ({ ...step, status: 'success' }))
            );
            store.setInstallStatus(partialRemoval ? 'warnings' : 'success');
        } catch (error) {
            const message =
                error instanceof Error
                    ? error.message
                    : typeof error === 'string'
                      ? error
                      : `${operation} failed.`;
            // A terminal outcome for a device the user already switched
            // away from is dropped, not published into the global store.
            if (!stillOwnsTerminal()) return;
            store.setInstallSteps(
                store.installSteps.map((step) => ({
                    ...step,
                    status: 'error',
                    errorMessage: message,
                }))
            );
            store.setInstallStatus('error');
            store.setError(message);
        } finally {
            if (mounted.current) setActiveEpoch((active) => (active === epoch ? null : active));
        }
    }, [isInstalling, operation, store]);

    return { initializeInstall, startInstall, isInstalling };
}
