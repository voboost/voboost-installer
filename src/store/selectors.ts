import { useAppStore } from './appStore';

export const useLanguage = () => useAppStore((state) => state.language);

export const useConnection = () =>
    useAppStore((state) => ({
        status: state.connectionStatus,
        device: state.connectedDevice,
    }));

export const useInstallProgress = () =>
    useAppStore((state) => ({
        status: state.installStatus,
        steps: state.installSteps,
        currentStep: state.currentInstallStep,
        log: state.installLog,
    }));
