import { useState } from 'react';
import { Button, MessageBar, MessageBarBody, Text } from '@fluentui/react-components';
import { ArrowDownload24Regular } from '@fluentui/react-icons';
import { useTranslation } from 'react-i18next';
import { Logo } from '../../components/Logo';
import { LogControls } from '../../components/LogControls';
import { WizardLayout } from '../../components/WizardLayout';
import { downloadLogs } from '../../services/logs';
import { requestAppExit } from '../../services/platform';
import type { StartupInspection } from '../../types/management';
import './UnknownInstallationScreen.css';

interface UnknownInstallationScreenProps {
    inspection: Extract<StartupInspection, { route: 'unknown' }>;
    onRetry: () => Promise<void>;
}

export function UnknownInstallationScreen({ inspection, onRetry }: UnknownInstallationScreenProps) {
    const { t } = useTranslation();
    const [busy, setBusy] = useState(false);
    const [result, setResult] = useState<{
        intent: 'success' | 'warning' | 'error';
        text: string;
    } | null>(null);
    const saveLogs = async () => {
        setBusy(true);
        try {
            const diagnostics = await downloadLogs(inspection.deviceSerial);
            if (!diagnostics) return;
            const { completeness, path, issues, installerLogPath } = diagnostics;
            if (completeness === 'complete') {
                setResult({ intent: 'success', text: t('logs.saved', { path }) });
            } else {
                setResult({
                    intent: completeness === 'partial' ? 'warning' : 'error',
                    text: t(completeness === 'partial' ? 'logs.partial' : 'logs.failedDevice', {
                        path,
                        reason: issues.join(', '),
                        installerLogPath: installerLogPath ?? path,
                    }),
                });
            }
        } catch (failure) {
            setResult({
                intent: 'error',
                text: failure instanceof Error ? failure.message : String(failure),
            });
        } finally {
            setBusy(false);
        }
    };
    return (
        <div className="unknown-installation">
            <header className="unknown-installation__header">
                <Logo className="unknown-installation__logo" />
                <h1>
                    <Text size={600} weight="semibold">
                        {t('inspection.unknownTitle')}
                    </Text>
                </h1>
            </header>
            <WizardLayout
                footer={
                    <div className="unknown-installation__footer">
                        <Button size="large" onClick={() => requestAppExit()} disabled={busy}>
                            {t('common.exit')}
                        </Button>
                        <LogControls />
                        <Button
                            size="large"
                            icon={<ArrowDownload24Regular />}
                            onClick={saveLogs}
                            disabled={busy}
                        >
                            {t('logs.download')}
                        </Button>
                        <Button
                            appearance="primary"
                            size="large"
                            onClick={() => void onRetry()}
                            disabled={busy}
                        >
                            {t('inspection.retry')}
                        </Button>
                    </div>
                }
            >
                <div className="unknown-installation__content">
                    <MessageBar intent="warning">
                        <MessageBarBody>{inspection.diagnostic}</MessageBarBody>
                    </MessageBar>
                    <Text>{t('inspection.unknownDescription')}</Text>
                    {result && (
                        <MessageBar intent={result.intent}>
                            <MessageBarBody>{result.text}</MessageBarBody>
                        </MessageBar>
                    )}
                </div>
            </WizardLayout>
        </div>
    );
}
