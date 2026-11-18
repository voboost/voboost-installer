import { useEffect, useRef, useState } from 'react';
import { useWizard } from 'react-use-wizard';
import { Button, Text, MessageBar, MessageBarBody, tokens } from '@fluentui/react-components';
import { CheckmarkCircle24Filled, Warning24Filled } from '@fluentui/react-icons';
import { useTranslation } from 'react-i18next';
import { WizardLayout } from '../../components/WizardLayout';
import { LogControls } from '../../components/LogControls';
import { injectBemClasses } from '../../utils/injectBemClasses';
import '../../components/MarkdownBlock';
import { getContent } from '../../content';
import { InstallStep } from '../../components/InstallStep';
import { useAppStore } from '../../store';
import { useInstall } from '../../hooks/useInstall';
import { useSharedStyles } from '../../styles/shared';
import './InstallScreen.css';

export function InstallScreen() {
    const sharedStyles = useSharedStyles();
    const { t } = useTranslation();
    const { nextStep, previousStep } = useWizard();

    const {
        connectedDevice,
        operationSerial,
        milestone,
        milestoneHistory,
        installStatus,
        installSteps,
        error,
        language,
        isUninstalling,
        isRestoreing,
        addLogEntry,
    } = useAppStore();

    const content = getContent(
        isRestoreing ? 'restore' : isUninstalling ? 'uninstall' : 'install',
        language
    );

    const { initializeInstall, startInstall, isInstalling } = useInstall();
    const [initDone, setInitDone] = useState(false);
    const initStarted = useRef(false);
    const isComplete = installStatus === 'success' || installStatus === 'warnings';

    useEffect(() => {
        if (!initStarted.current) {
            initStarted.current = true;
            initializeInstall().then(setInitDone);
        }
    }, [initializeInstall]);

    const handleInstall = () => {
        startInstall();
    };

    const handleRetry = () => {
        addLogEntry({ level: 'info', message: t('common.retrying') });
        addLogEntry({ level: 'empty', message: '' });
        startInstall();
    };

    const footer = (
        <div className="install-screen__footer">
            <div style={{ display: 'flex', gap: '8px' }}>
                <Button size="large" onClick={() => previousStep()} disabled={isInstalling}>
                    {t('common.back', 'Back')}
                </Button>
                <LogControls
                    diagnosticDeviceSerial={
                        isInstalling ? undefined : (operationSerial ?? connectedDevice?.serial)
                    }
                />
            </div>
            <div className={sharedStyles.footerActions}>
                {installStatus === 'error' && (
                    <Button size="large" onClick={handleRetry} disabled={isInstalling}>
                        {t('common.retry', 'Retry')}
                    </Button>
                )}
                <Button
                    appearance="primary"
                    size="large"
                    onClick={() => {
                        if (isComplete) {
                            addLogEntry({
                                level: 'info',
                                message: 'Proceeding to completion screen',
                            });
                            addLogEntry({ level: 'empty', message: '' });
                            nextStep();
                        } else {
                            handleInstall();
                        }
                    }}
                    disabled={installStatus === 'running' || !initDone}
                    className={sharedStyles.primaryButton}
                >
                    {isComplete
                        ? t('common.next', 'Next')
                        : isRestoreing
                          ? t('restore.button', 'Start Restore')
                          : isUninstalling
                            ? t('uninstall.button', 'Start Uninstall')
                            : t('install.button', 'Start Installation')}
                </Button>
            </div>
        </div>
    );

    return (
        <WizardLayout footer={footer}>
            <div style={{ display: 'flex', flexDirection: 'column', gap: '24px' }}>
                <div
                    dangerouslySetInnerHTML={{ __html: injectBemClasses(content, 'page-title') }}
                />
                {error && (
                    <MessageBar intent="error">
                        <MessageBarBody>{error}</MessageBarBody>
                    </MessageBar>
                )}

                {installStatus === 'success' && (
                    <div
                        style={{
                            display: 'flex',
                            alignItems: 'center',
                            gap: '12px',
                            color: tokens.colorPaletteGreenForeground1,
                        }}
                    >
                        <CheckmarkCircle24Filled />
                        <Text
                            size={400}
                            weight="semibold"
                            style={{ fontSize: '18px', lineHeight: '1.5' }}
                        >
                            {t(
                                isRestoreing
                                    ? 'restore.success'
                                    : isUninstalling
                                      ? 'uninstall.success'
                                      : 'install.success'
                            )}
                        </Text>
                    </div>
                )}

                {installStatus === 'warnings' && (
                    <MessageBar intent="warning" icon={<Warning24Filled />}>
                        <MessageBarBody>
                            {t(isUninstalling ? 'uninstall.partial' : 'install.warnings')}
                        </MessageBarBody>
                    </MessageBar>
                )}

                <div className="install-screen__steps">
                    {installSteps.map((step) => (
                        <InstallStep
                            key={step.executionKey}
                            label={step.label}
                            status={step.status}
                            errorMessage={step.errorMessage}
                        />
                    ))}
                    {milestoneHistory.length > 0 && (
                        <ol className="install-screen__stages" aria-label={t('install.stages')}>
                            {milestoneHistory.map((stage, index) => (
                                <li
                                    key={`${stage}-${index}`}
                                    aria-current={
                                        installStatus === 'running' &&
                                        index === milestoneHistory.length - 1 &&
                                        stage === milestone
                                            ? 'step'
                                            : undefined
                                    }
                                >
                                    {t(`milestones.${stage}`)}
                                </li>
                            ))}
                        </ol>
                    )}
                </div>
            </div>
        </WizardLayout>
    );
}
