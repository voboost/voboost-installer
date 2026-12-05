import { useEffect } from 'react';
import { Wizard } from 'react-use-wizard';
import { FluentProvider, webLightTheme, webDarkTheme } from '@fluentui/react-components';
import { useAppStore } from './store';
import type { WizardStep } from './store/types';
import { getVersion } from '@tauri-apps/api/app';
import { useDarkMode } from './hooks/useDarkMode';
import { useStartupInspection } from './hooks/useStartupInspection';
import { useInstallerProgress } from './hooks/useInstallerProgress';

import { WizardHeader } from './components/WizardHeader';

// Screens
import { WelcomeScreen } from './screens/WelcomeScreen';
import { ConnectionScreen } from './screens/ConnectionScreen';
import { InstallScreen } from './screens/InstallScreen';
import { CompleteScreen } from './screens/CompleteScreen';
import { StartupScreen } from './screens/StartupScreen';
import { CurrentOperationScreen } from './screens/CurrentOperationScreen';
import { ManagementScreen } from './screens/ManagementScreen';
import { UnknownInstallationScreen } from './screens/UnknownInstallationScreen';

import { useTranslation } from 'react-i18next';
import './App.css';

function App() {
    useInstallerProgress();
    const isDarkMode = useDarkMode();
    const theme = isDarkMode ? webDarkTheme : webLightTheme;
    const {
        currentStep,
        reinstallSerial,
        connectedDevice,
        setCurrentStep,
        isUninstalling,
        error,
        operationSerial,
        operationEpoch,
        operationOrigin,
        operationInspection,
        installStatus,
    } = useAppStore();
    const { t } = useTranslation();
    const startup = useStartupInspection();
    const refreshStartup = startup.refresh;
    const postCompletionReadinessFailure = error?.includes(
        'device operation completed, but readiness was not confirmed:'
    );

    useEffect(() => {
        if (postCompletionReadinessFailure) {
            void refreshStartup();
        }
    }, [postCompletionReadinessFailure, refreshStartup]);

    useEffect(() => {
        if (operationOrigin !== 'management' || installStatus !== 'success' || !startup.ready)
            return;
        const state = useAppStore.getState();
        if (state.operationEpoch !== operationEpoch || state.operationSerial !== operationSerial)
            return;
        // A Zustand write can render before refresh's React state commits. Keep the
        // management session mounted until its replacement route is ready.
        useAppStore.setState({
            operationSerial: null,
            operationOrigin: null,
            operationInspection: null,
        });
    }, [operationOrigin, installStatus, operationEpoch, operationSerial, startup.ready]);

    useEffect(() => {
        getVersion()
            .then((v) => {
                useAppStore.getState().addLogEntry({
                    level: 'info',
                    message: `Voboost Install ${v} started`,
                });
            })
            .catch(() => {
                useAppStore
                    .getState()
                    .addLogEntry({ level: 'info', message: 'Voboost Install started' });
            });
    }, []);

    const steps = [
        { id: 'connection', label: t('steps.connect', 'Connect') },
        {
            id: 'install',
            label: isUninstalling
                ? t('steps.uninstall', 'Uninstall')
                : t('steps.install', 'Install'),
        },
        { id: 'complete', label: t('steps.done', 'Done') },
    ];

    const getStepIndex = () => {
        const i = steps.findIndex((s) => s.id === currentStep);
        return i === -1 ? 0 : i + 1;
    };

    const ownsWizard =
        (reinstallSerial !== null &&
            (!connectedDevice || reinstallSerial === connectedDevice.serial)) ||
        (operationSerial !== null &&
            operationOrigin === 'wizard' &&
            installStatus !== 'idle' &&
            !postCompletionReadinessFailure);
    let content;
    if (operationSerial !== null && operationOrigin === 'management' && operationInspection) {
        content = <ManagementScreen inspection={operationInspection} onRefresh={startup.refresh} />;
    } else if (!ownsWizard && !startup.ready) {
        content = <StartupScreen />;
    } else if (!ownsWizard && startup.diagnostic) {
        content = <StartupScreen diagnostic={startup.diagnostic} onRetry={startup.refresh} />;
    } else if (!ownsWizard && startup.inspection?.route === 'current-operation') {
        content = (
            <CurrentOperationScreen inspection={startup.inspection} onRefresh={startup.refresh} />
        );
    } else if (!ownsWizard && startup.inspection?.route === 'cluster-install-pending') {
        content = (
            <StartupScreen
                clusterPending
                diagnostic={startup.inspection.diagnostic}
                onRetry={startup.refresh}
            />
        );
    } else if (!ownsWizard && startup.inspection?.route === 'management') {
        content = <ManagementScreen inspection={startup.inspection} onRefresh={startup.refresh} />;
    } else if (!ownsWizard && startup.inspection?.route === 'unknown') {
        content = (
            <UnknownInstallationScreen inspection={startup.inspection} onRetry={startup.refresh} />
        );
    } else if (postCompletionReadinessFailure) {
        content = <StartupScreen diagnostic={error} onRetry={startup.refresh} />;
    } else {
        content = (
            <Wizard
                startIndex={getStepIndex()}
                onStepChange={(index) => {
                    // Startup reinspection may remount the wizard after a transport loss.
                    // Resume its actual step instead of reopening Welcome.
                    const order: WizardStep[] = ['welcome', 'connection', 'install', 'complete'];
                    setCurrentStep(order[index]);
                }}
                header={<WizardHeader steps={steps} />}
            >
                <WelcomeScreen />
                <ConnectionScreen />
                <InstallScreen />
                <CompleteScreen />
            </Wizard>
        );
    }

    return (
        <FluentProvider theme={theme} style={{ height: '100vh', width: '100vw' }}>
            <div className="app-container">{content}</div>
        </FluentProvider>
    );
}

export default App;
