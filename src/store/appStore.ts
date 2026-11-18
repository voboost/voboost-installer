import { create } from 'zustand';
import type { AppState } from './types';
let guiLogSequence = 0;

const initialState = {
    // Language
    language: 'en' as const,

    // Wizard
    currentStep: 'welcome' as const,
    canGoNext: false,

    connectionStatus: 'searching' as const,
    connectedDevice: null,

    // Installation / Uninstallation
    reinstallSerial: null,
    isUninstalling: false,
    isRestoreing: false,

    // Installation
    operationEpoch: 0,
    operationSerial: null,
    operationOrigin: null,
    operationInspection: null,
    milestone: null,
    milestoneHistory: [],
    installStatus: 'idle' as const,
    installSteps: [],
    currentInstallStep: 0,
    installLog: [],
    showGlobalLog: false,

    // Errors
    error: null,
};

export const useAppStore = create<AppState>((set) => ({
    ...initialState,

    // Language
    setLanguage: (language) => set({ language }),

    // Wizard
    setCurrentStep: (currentStep) => set({ currentStep }),
    setCanGoNext: (canGoNext) => set({ canGoNext }),

    // Connection
    setConnectionStatus: (connectionStatus) => set({ connectionStatus }),
    setConnectedDevice: (connectedDevice) =>
        set((state) => {
            // An owned operation includes its expected reboot disconnects.
            // A different observed device permanently revokes that ownership.
            const keepsOperation =
                state.operationSerial !== null &&
                (!connectedDevice || connectedDevice.serial === state.operationSerial);
            const revokesOperation = state.operationSerial !== null && !keepsOperation;
            return {
                connectedDevice,
                reinstallSerial:
                    !connectedDevice || connectedDevice.serial === state.reinstallSerial
                        ? state.reinstallSerial
                        : null,
                connectionStatus: connectedDevice ? 'connected' : 'searching',
                operationSerial: keepsOperation ? state.operationSerial : null,
                operationOrigin: keepsOperation ? state.operationOrigin : null,
                operationInspection: keepsOperation ? state.operationInspection : null,
                operationEpoch:
                    keepsOperation || state.connectedDevice?.serial === connectedDevice?.serial
                        ? state.operationEpoch
                        : state.operationEpoch + 1,
                ...(revokesOperation
                    ? {
                          installStatus: 'idle' as const,
                          installSteps: state.installSteps.map((step) => ({
                              ...step,
                              status: 'pending' as const,
                              errorMessage: undefined,
                          })),
                          currentInstallStep: 0,
                          milestone: null,
                          milestoneHistory: [],
                          error: null,
                      }
                    : {}),
            };
        }),

    // Installation / Uninstallation
    setIsUninstalling: (isUninstalling) =>
        set((state) => ({
            isUninstalling,
            isRestoreing: isUninstalling ? false : state.isRestoreing,
        })),
    setIsRestoreing: (isRestoreing) =>
        set((state) => ({
            isRestoreing,
            isUninstalling: isRestoreing ? false : state.isUninstalling,
        })),

    // Installation
    setInstallStatus: (installStatus) => set({ installStatus }),
    setInstallSteps: (installSteps) => set({ installSteps }),
    setCurrentInstallStep: (currentInstallStep) => set({ currentInstallStep }),
    addLogEntry: (entry) =>
        set((state) => {
            const level =
                entry.level === 'success' ? 'info' : entry.level === 'warn' ? 'error' : entry.level;
            const record = {
                ...entry,
                schemaVersion: 1 as const,
                sequence: entry.sequence ?? ++guiLogSequence,
                timestamp: entry.timestamp ?? new Date().toISOString(),
                source: entry.source ?? { kind: 'installer', id: 'gui' },
                component: entry.component ?? 'installer',
                level,
                fields: entry.fields ?? (entry.level === 'success' ? { outcome: 'success' } : {}),
            };
            const logs = [...state.installLog, record];
            let excess = logs.filter((item) => item.level === level).length - 2000;
            return { installLog: logs.filter((item) => item.level !== level || excess-- <= 0) };
        }),
    clearLog: () => set({ installLog: [] }),
    setShowGlobalLog: (showGlobalLog) => set({ showGlobalLog }),

    // Errors
    setError: (error) => set({ error }),

    // Reset
    reset: () =>
        set((state) => ({
            ...initialState,
            operationEpoch: state.operationEpoch + 1,
        })),
}));
