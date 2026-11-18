import type { StartupInspection } from '../types/management';
import type { AdbDevice } from '../types/adb';

export type Language = 'en' | 'ru';

export type WizardStep = 'welcome' | 'connection' | 'install' | 'complete';

export type ConnectionStatus = 'searching' | 'connected' | 'unauthorized' | 'error';

export type InstallStatus = 'idle' | 'running' | 'success' | 'warnings' | 'error';

export interface UIInstallStep {
    id: string;
    executionKey: string;
    label: string;
    status: 'pending' | 'running' | 'success' | 'warning' | 'error';
    errorMessage?: string;
}

export interface LogEntry {
    schemaVersion?: 1;
    sequence?: number;
    source?: { kind: string; id?: string };
    component?: string;
    fields?: Record<string, string>;
    timestamp: string;
    level: 'debug' | 'info' | 'warn' | 'error' | 'success' | 'empty';
    message: string;
}

export interface AppState {
    // Language
    language: Language;
    setLanguage: (lang: Language) => void;

    // Wizard navigation
    currentStep: WizardStep;
    setCurrentStep: (step: WizardStep) => void;
    canGoNext: boolean;
    setCanGoNext: (can: boolean) => void;

    // Connection
    connectionStatus: ConnectionStatus;
    setConnectionStatus: (status: ConnectionStatus) => void;
    connectedDevice: AdbDevice | null;
    setConnectedDevice: (device: AdbDevice | null) => void;

    // Installation / Uninstallation
    reinstallSerial: string | null;
    isUninstalling: boolean;
    setIsUninstalling: (isUninstalling: boolean) => void;
    isRestoreing: boolean;
    setIsRestoreing: (isRestoreing: boolean) => void;

    // Installation
    operationEpoch: number;
    operationSerial: string | null;
    operationOrigin: 'wizard' | 'management' | null;
    operationInspection: Extract<StartupInspection, { route: 'management' }> | null;
    milestone: string | null;
    milestoneHistory: string[];
    installStatus: InstallStatus;
    setInstallStatus: (status: InstallStatus) => void;
    installSteps: UIInstallStep[];
    setInstallSteps: (steps: UIInstallStep[]) => void;
    currentInstallStep: number;
    setCurrentInstallStep: (step: number) => void;
    installLog: LogEntry[];
    addLogEntry: (entry: Omit<LogEntry, 'timestamp'> & { timestamp?: string }) => void;
    clearLog: () => void;
    showGlobalLog: boolean;
    setShowGlobalLog: (show: boolean) => void;

    // Errors
    error: string | null;
    setError: (error: string | null) => void;

    // Reset
    reset: () => void;
}
