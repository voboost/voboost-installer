import { ActionButton } from '../ActionButton/ActionButton';
import { useId, useState } from 'react';
import {
    Spinner,
    Toast,
    Toaster,
    ToastTitle,
    ToggleButton,
    Tooltip,
    useToastController,
} from '@fluentui/react-components';
import { ArrowDownload24Regular, Copy24Regular, Checkmark24Regular } from '@fluentui/react-icons';
import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../store';
import { writeClipboardText } from '../../services/clipboard';
import { downloadLogs } from '../../services/logs';
import { serializeLogs } from '../LogViewer/logPresentation';
import './LogControls.css';

type CopyState = 'idle' | 'copied' | 'error';

export function LogControls({ diagnosticDeviceSerial }: { diagnosticDeviceSerial?: string } = {}) {
    const { t } = useTranslation();
    const { showGlobalLog, setShowGlobalLog, installLog } = useAppStore();
    const [copyState, setCopyState] = useState<CopyState>('idle');

    const handleCopy = async () => {
        const logText = serializeLogs(installLog);

        try {
            await writeClipboardText(logText);
            setCopyState('copied');
            setTimeout(() => setCopyState('idle'), 2000);
        } catch {
            setCopyState('error');
        }
    };

    const copyLabel =
        copyState === 'copied'
            ? t('common.copied', 'Copied')
            : copyState === 'error'
              ? t('common.copyFailed', 'Copy failed')
              : t('common.copyLog', 'Copy Log');

    return (
        <div className="log-controls">
            <ToggleButton
                size="large"
                checked={showGlobalLog}
                onClick={() => setShowGlobalLog(!showGlobalLog)}
            >
                {t('common.log', 'Log')}
            </ToggleButton>

            <Tooltip content={copyLabel} relationship="label">
                <ActionButton
                    className="log-controls__copy"
                    size="large"
                    icon={copyState === 'copied' ? <Checkmark24Regular /> : <Copy24Regular />}
                    appearance="subtle"
                    onClick={handleCopy}
                    aria-label={copyLabel}
                />
            </Tooltip>
            {diagnosticDeviceSerial && (
                <DiagnosticsDownload deviceSerial={diagnosticDeviceSerial} />
            )}
        </div>
    );
}

function DiagnosticsDownload({ deviceSerial }: { deviceSerial: string }) {
    const { t } = useTranslation();
    const toasterId = useId();
    const { dispatchToast } = useToastController(toasterId);
    const [busy, setBusy] = useState(false);

    const download = async () => {
        setBusy(true);
        try {
            const result = await downloadLogs(deviceSerial);
            if (!result) return;
            const { path, completeness, issues, installerLogPath } = result;
            const reason = issues.join(', ');
            const text =
                completeness === 'complete'
                    ? t('logs.saved', { path })
                    : t(completeness === 'partial' ? 'logs.partial' : 'logs.failedDevice', {
                          path,
                          reason,
                          installerLogPath: installerLogPath ?? path,
                      });
            const intent =
                completeness === 'complete'
                    ? 'success'
                    : completeness === 'partial'
                      ? 'warning'
                      : 'error';
            dispatchToast(
                <Toast>
                    <ToastTitle>{text}</ToastTitle>
                </Toast>,
                { intent }
            );
        } catch (error) {
            const reason = error instanceof Error ? error.message : String(error);
            dispatchToast(
                <Toast>
                    <ToastTitle>{t('logs.failed', { reason })}</ToastTitle>
                </Toast>,
                { intent: 'error' }
            );
        } finally {
            setBusy(false);
        }
    };

    return (
        <>
            <Toaster toasterId={toasterId} position="top-end" />
            <ActionButton
                size="large"
                disabled={busy}
                icon={busy ? <Spinner size="tiny" /> : <ArrowDownload24Regular />}
                onClick={() => void download()}
            >
                {busy ? t('logs.downloading') : t('logs.download')}
            </ActionButton>
        </>
    );
}
