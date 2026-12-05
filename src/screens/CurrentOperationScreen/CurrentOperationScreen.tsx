import { useEffect, useState } from 'react';
import { Button, MessageBar, MessageBarBody, Spinner, Text } from '@fluentui/react-components';
import { useTranslation } from 'react-i18next';
import { LogControls } from '../../components/LogControls';
import { Logo } from '../../components/Logo';
import { WizardLayout } from '../../components/WizardLayout';
import { retryCurrentOperation } from '../../services/management';
import { requestAppExit } from '../../services/platform';
import type { StartupInspection } from '../../types/management';
import './CurrentOperationScreen.css';

interface CurrentOperationScreenProps {
    inspection: Extract<StartupInspection, { route: 'current-operation' }>;
    onRefresh: () => Promise<void>;
}

export function CurrentOperationScreen({ inspection, onRefresh }: CurrentOperationScreenProps) {
    const { t } = useTranslation();
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [partialInspection, setPartialInspection] = useState<
        CurrentOperationScreenProps['inspection'] | null
    >(null);
    const partialRemoval = partialInspection === inspection;
    const failed = inspection.operation.outcome === 'failed';

    useEffect(() => {
        if (failed) return;
        let cancelled = false;
        let timer = window.setTimeout(async function poll() {
            await onRefresh();
            if (!cancelled) timer = window.setTimeout(poll, 1500);
        }, 1500);
        return () => {
            cancelled = true;
            window.clearTimeout(timer);
        };
    }, [failed, onRefresh]);

    const retry = async () => {
        setBusy(true);
        setError(null);
        try {
            // The failed snapshot owns the retry identity: the backend must
            // re-read the same transaction and sequence before admission, so a
            // foreign operation that replaced the report cannot be retried.
            const outcome = await retryCurrentOperation(
                inspection.deviceSerial,
                inspection.operation.operation,
                inspection.operation.transactionId,
                inspection.operation.statusSequence
            );
            if (outcome?.state === 'partial') {
                setPartialInspection(inspection);
                return;
            }
            await onRefresh();
        } catch (failure) {
            setError(failure instanceof Error ? failure.message : String(failure));
        } finally {
            setBusy(false);
        }
    };

    return (
        <div className="current-operation">
            <header className="current-operation__header">
                <Logo className="current-operation__logo" />
                <h1>
                    <Text size={600} weight="semibold">
                        {t('operation.title')}
                    </Text>
                </h1>
            </header>
            <WizardLayout
                footer={
                    <div className="current-operation__footer">
                        <div className="current-operation__footer-group">
                            <Button size="large" onClick={() => requestAppExit()} disabled={busy}>
                                {t('common.exit')}
                            </Button>
                            <LogControls
                                diagnosticDeviceSerial={
                                    inspection.operation.outcome === 'running' || busy
                                        ? undefined
                                        : inspection.deviceSerial
                                }
                            />
                        </div>
                        {(partialRemoval || (failed && inspection.operation.retryAvailable)) && (
                            <Button
                                appearance="primary"
                                size="large"
                                onClick={partialRemoval ? () => void onRefresh() : retry}
                                disabled={busy}
                            >
                                {partialRemoval
                                    ? t('inspection.retry')
                                    : t(busy ? 'common.retrying' : 'common.retry')}
                            </Button>
                        )}
                    </div>
                }
            >
                <div className="current-operation__content">
                    {!failed && <Spinner size="large" />}
                    <dl className="current-operation__facts">
                        <dt>{t('operation.kind')}</dt>
                        <dd>{t(`operation.kinds.${inspection.operation.operation}`)}</dd>
                        {!partialRemoval && (
                            <>
                                <dt>{t('operation.phase')}</dt>
                                <dd>{inspection.operation.phase}</dd>
                                <dt>{t('operation.state')}</dt>
                                <dd>{t(`operation.outcomes.${inspection.operation.outcome}`)}</dd>
                            </>
                        )}
                        <dt>{t('management.device')}</dt>
                        <dd>{inspection.deviceSerial}</dd>
                    </dl>
                    {partialRemoval && (
                        <MessageBar intent="warning">
                            <MessageBarBody>{t('uninstall.partial')}</MessageBarBody>
                        </MessageBar>
                    )}
                    {!partialRemoval && inspection.operation.errorMessage && (
                        <MessageBar intent="error">
                            <MessageBarBody>
                                {inspection.operation.errorCode
                                    ? `${inspection.operation.errorCode}: `
                                    : ''}
                                {inspection.operation.errorMessage}
                            </MessageBarBody>
                        </MessageBar>
                    )}
                    {!partialRemoval && failed && !inspection.operation.retryAvailable && (
                        <MessageBar intent="warning">
                            <MessageBarBody>{t('operation.retryUnavailable')}</MessageBarBody>
                        </MessageBar>
                    )}
                    {error && (
                        <MessageBar intent="error">
                            <MessageBarBody>{error}</MessageBarBody>
                        </MessageBar>
                    )}
                </div>
            </WizardLayout>
        </div>
    );
}
