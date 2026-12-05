import { Button, MessageBar, MessageBarBody, Spinner, Text } from '@fluentui/react-components';
import { useTranslation } from 'react-i18next';
import { Logo } from '../../components/Logo';
import { LogControls } from '../../components/LogControls';
import { WizardLayout } from '../../components/WizardLayout';
import { requestAppExit } from '../../services/platform';
import './StartupScreen.css';

interface StartupScreenProps {
    clusterPending?: boolean;
    diagnostic?: string | null;
    onRetry?: () => void;
}

export function StartupScreen({ clusterPending, diagnostic, onRetry }: StartupScreenProps) {
    const { t } = useTranslation();
    return (
        <div className="startup-screen">
            <header className="startup-screen__header">
                <Logo className="startup-screen__logo" />
            </header>
            <WizardLayout
                footer={
                    <div className="startup-screen__footer">
                        <Button size="large" onClick={() => requestAppExit()}>
                            {t('common.exit')}
                        </Button>
                        <LogControls />
                        {(clusterPending || diagnostic) && onRetry && (
                            <Button appearance="primary" size="large" onClick={onRetry}>
                                {t('inspection.retry')}
                            </Button>
                        )}
                    </div>
                }
            >
                <div className="startup-screen__body">
                    {clusterPending ? (
                        <>
                            <h1>
                                <Text size={700} weight="semibold">
                                    {t('inspection.clusterPending')}
                                </Text>
                            </h1>
                            <Text role="status">{t('inspection.androidInstalled')}</Text>
                            {diagnostic && (
                                <MessageBar intent="warning">
                                    <MessageBarBody>{diagnostic}</MessageBarBody>
                                </MessageBar>
                            )}
                        </>
                    ) : diagnostic ? (
                        <>
                            <h1>
                                <Text size={700} weight="semibold">
                                    {t('inspection.unknownTitle')}
                                </Text>
                            </h1>
                            <MessageBar intent="error">
                                <MessageBarBody>{diagnostic}</MessageBarBody>
                            </MessageBar>
                            <Text>{t('inspection.unknownDescription')}</Text>
                        </>
                    ) : (
                        <>
                            <Spinner size="large" />
                            <Text size={500} weight="semibold">
                                {t('inspection.checking')}
                            </Text>
                        </>
                    )}
                </div>
            </WizardLayout>
        </div>
    );
}
