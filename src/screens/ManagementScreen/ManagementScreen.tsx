import { SelectControl } from '../../components/SelectControl/SelectControl';
import { ActionButton } from '../../components/ActionButton/ActionButton';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import {
    Dialog,
    DialogActions,
    DialogBody,
    DialogContent,
    DialogSurface,
    DialogTitle,
    DialogTrigger,
    MessageBar,
    MessageBarBody,
    Text,
    Spinner,
    Button,
    Toast,
    ToastTitle,
    ToastTrigger,
    Toaster,
    useId,
    useToastController,
} from '@fluentui/react-components';
import { ArrowDownload24Regular, Dismiss20Regular } from '@fluentui/react-icons';
import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../store';
import { LogControls } from '../../components/LogControls';
import { Logo } from '../../components/Logo';
import { WizardLayout } from '../../components/WizardLayout';
import { runDeviceUpdate, runRestore, runUninstall } from '../../services/adb';
import { downloadLogs, type DiagnosticResult } from '../../services/logs';
import { setStartupMode } from '../../services/management';
import { requestAppExit } from '../../services/platform';
import type { StartupInspection, StartupMode } from '../../types/management';
import './ManagementScreen.css';

interface ManagementScreenProps {
    inspection: Extract<StartupInspection, { route: 'management' }>;
    onRefresh: () => Promise<void>;
}

type Action = 'mode' | 'update' | 'restore' | 'logs' | 'uninstall' | null;

export function ManagementScreen(props: ManagementScreenProps) {
    return <ManagementSession key={props.inspection.deviceSerial} {...props} />;
}

function ManagementSession({ inspection, onRefresh }: ManagementScreenProps) {
    const { t } = useTranslation();
    const toasterId = useId('management-results');
    const { dispatchToast, dismissAllToasts } = useToastController(toasterId);
    const milestone = useAppStore((state) => state.milestone);
    const [draft, setDraft] = useState<{
        confirmed: StartupMode;
        value: StartupMode;
    } | null>(null);
    const mode = draft && draft.value !== draft.confirmed ? draft.value : inspection.startupMode;
    const mounted = useRef(true);
    const running = useRef(false);
    const refresh = useRef(onRefresh);
    useLayoutEffect(() => {
        refresh.current = onRefresh;
    }, [onRefresh]);
    useEffect(() => {
        mounted.current = true;
        return () => {
            mounted.current = false;
            dismissAllToasts();
        };
    }, [dismissAllToasts]);
    const [active, setActive] = useState<Action>(null);
    const showResult = (intent: 'success' | 'warning' | 'error', text: string) =>
        dispatchToast(
            <Toast data-operation-result={intent}>
                <ToastTitle
                    action={
                        <ToastTrigger disableButtonEnhancement>
                            <Button
                                appearance="transparent"
                                size="small"
                                icon={<Dismiss20Regular />}
                                aria-label={t('common.close')}
                            />
                        </ToastTrigger>
                    }
                >
                    {text}
                </ToastTitle>
            </Toast>,
            { intent, timeout: intent === 'success' ? 6000 : -1 }
        );

    const refreshInspection = async () => {
        const state = useAppStore.getState();
        await refresh.current();
        if (
            useAppStore.getState().operationEpoch === state.operationEpoch &&
            state.operationOrigin === 'management' &&
            state.operationSerial === inspection.deviceSerial
        ) {
            useAppStore.setState({
                operationSerial: null,
                operationOrigin: null,
                operationInspection: null,
            });
        }
    };

    const run = async (action: Exclude<Action, null>, operation: () => Promise<unknown>) => {
        if (running.current || !mounted.current) return;
        const state = useAppStore.getState();
        if (state.installStatus === 'running') return;
        const mutation = action !== 'logs';
        const epoch = state.operationEpoch + 1;
        if (mutation)
            useAppStore.setState({
                operationSerial: inspection.deviceSerial,
                operationOrigin: 'management',
                operationInspection: inspection,
                operationEpoch: epoch,
                milestone: 'prepare',
                milestoneHistory: ['prepare'],
                installStatus: 'running',
                error: null,
            });
        const ownsOperation = () =>
            mounted.current &&
            (!mutation ||
                (useAppStore.getState().operationEpoch === epoch &&
                    useAppStore.getState().operationSerial === inspection.deviceSerial &&
                    (!useAppStore.getState().connectedDevice ||
                        useAppStore.getState().connectedDevice?.serial ===
                            inspection.deviceSerial)));
        running.current = true;
        setActive(action);
        dismissAllToasts();
        try {
            const value = await operation();
            if (!ownsOperation()) return;
            if (action === 'mode') setDraft(null);
            if (action === 'logs') {
                const diagnostics = value as DiagnosticResult | null;
                if (!diagnostics) return;
                const { completeness, path, issues, installerLogPath } = diagnostics;
                if (completeness === 'complete') {
                    showResult('success', t('logs.saved', { path }));
                } else {
                    const reason = issues.join(', ');
                    showResult(
                        completeness === 'partial' ? 'warning' : 'error',
                        t(completeness === 'partial' ? 'logs.partial' : 'logs.failedDevice', {
                            path,
                            reason,
                            installerLogPath: installerLogPath ?? path,
                        })
                    );
                }
                return;
            }
            if (
                action === 'uninstall' &&
                value &&
                typeof value === 'object' &&
                'state' in value &&
                value.state === 'partial'
            ) {
                useAppStore.setState({ installStatus: 'warnings' });
                showResult('warning', t('uninstall.partial'));
                return;
            }
            if (mutation) {
                await refresh.current();
                if (!ownsOperation()) return;
                // App releases route ownership after the refreshed React snapshot commits.
                useAppStore.setState({ installStatus: 'success' });
            }
            showResult('success', t(`management.results.${action}`));
        } catch (failure) {
            if (!ownsOperation()) return;
            const text = failure instanceof Error ? failure.message : String(failure);
            if (mutation) useAppStore.setState({ installStatus: 'error', error: text });
            showResult('error', text);
        } finally {
            running.current = false;
            if (mounted.current) setActive(null);
        }
    };

    return (
        <div className="management-screen">
            <Toaster toasterId={toasterId} position="top-end" />
            <header className="management-screen__header">
                <Logo className="management-screen__logo" />
                <div>
                    <h1>
                        <Text size={600} weight="semibold">
                            {t('management.title')}
                        </Text>
                    </h1>
                    <Text block>{t('management.subtitle')}</Text>
                </div>
            </header>
            <WizardLayout
                footer={
                    <div className="management-screen__footer">
                        <ActionButton
                            size="large"
                            onClick={() => requestAppExit()}
                            disabled={active !== null}
                        >
                            {t('common.exit')}
                        </ActionButton>
                        <LogControls />
                        <ActionButton
                            size="large"
                            onClick={() => void refreshInspection()}
                            disabled={active !== null}
                        >
                            {t('inspection.retry')}
                        </ActionButton>
                    </div>
                }
            >
                <div className="management-screen__content" aria-busy={active !== null}>
                    {active !== null && active !== 'logs' && (
                        <Spinner
                            label={
                                (active === 'update' ||
                                    active === 'restore' ||
                                    active === 'uninstall') &&
                                milestone
                                    ? t(`milestones.${milestone}`)
                                    : t('operation.outcomes.running')
                            }
                        />
                    )}
                    {inspection.diagnostic && (
                        <MessageBar intent="warning">
                            <MessageBarBody>{inspection.diagnostic}</MessageBarBody>
                        </MessageBar>
                    )}

                    <section
                        className="management-screen__facts"
                        aria-label={t('management.facts')}
                    >
                        <dl>
                            <div className="management-screen__fact">
                                <dt>{t('management.device')}</dt>
                                <dd>{inspection.deviceSerial}</dd>
                            </div>
                            <div className="management-screen__fact">
                                <dt>{t('management.installedVersion')}</dt>
                                <dd>{inspection.installedVersion}</dd>
                            </div>
                            <div className="management-screen__fact">
                                <dt>{t('management.installerVersion')}</dt>
                                <dd>{inspection.installerVersion}</dd>
                            </div>
                            <div className="management-screen__fact">
                                <dt>{t('management.health')}</dt>
                                <dd>{t(`management.healthValues.${inspection.health}`)}</dd>
                            </div>
                            <div className="management-screen__fact">
                                <dt>{t('management.startupMode')}</dt>
                                <dd>{t(`management.modes.${inspection.startupMode}`)}</dd>
                            </div>
                            <div className="management-screen__fact">
                                <dt>{t('management.daemon')}</dt>
                                <dd>{t(`management.daemonValues.${inspection.daemonStatus}`)}</dd>
                            </div>
                            <div className="management-screen__fact">
                                <dt>{t('management.content')}</dt>
                                <dd>
                                    {t(`management.contentValues.${inspection.contentRelation}`)}
                                </dd>
                            </div>
                        </dl>
                        <details className="management-screen__technical">
                            <summary>{t('management.technicalDetails')}</summary>
                            <dl>
                                <div className="management-screen__fact">
                                    <dt>{t('management.generation')}</dt>
                                    <dd>
                                        {inspection.activeGeneration ?? t('management.notObserved')}
                                    </dd>
                                </div>
                                <div className="management-screen__fact">
                                    <dt>{t('management.lastOperation')}</dt>
                                    <dd>
                                        {inspection.lastOperation
                                            ? `${inspection.lastOperation.operation}: ${inspection.lastOperation.phase} (${inspection.lastOperation.outcome})`
                                            : t('management.notObserved')}
                                    </dd>
                                </div>
                            </dl>
                        </details>
                    </section>

                    <section
                        className="management-screen__actions"
                        aria-label={t('management.actions')}
                    >
                        {inspection.actions.upgrade && (
                            <div className="management-screen__action-card">
                                <div>
                                    <Text block weight="semibold">
                                        {t('management.updateTitle')}
                                    </Text>
                                    <Text block>{t('management.updateDescription')}</Text>
                                </div>
                                <ActionButton
                                    disabled={active !== null}
                                    onClick={() =>
                                        void run('update', () =>
                                            runDeviceUpdate(inspection.deviceSerial)
                                        )
                                    }
                                >
                                    {t('management.updateTitle')}
                                </ActionButton>
                            </div>
                        )}
                        {!inspection.actions.upgrade &&
                            (inspection.health === 'healthy' || inspection.health === 'degraded') &&
                            inspection.actions.uninstall &&
                            inspection.contentRelation !== 'unknown' &&
                            inspection.versionRelation !== 'older' &&
                            (inspection.health === 'degraded' ||
                                inspection.contentRelation === 'different' ||
                                (inspection.versionRelation !== 'unknown' &&
                                    inspection.versionRelation !== 'equal')) && (
                                <div className="management-screen__action-card">
                                    <div>
                                        <Text block weight="semibold">
                                            {t('management.reinstallTitle')}
                                        </Text>
                                        <Text block>{t('management.reinstallDescription')}</Text>
                                    </div>
                                    <ActionButton
                                        disabled={active !== null}
                                        onClick={() => {
                                            useAppStore.setState({
                                                reinstallSerial: inspection.deviceSerial,
                                                operationSerial: null,
                                                operationOrigin: null,
                                                operationInspection: null,
                                                operationEpoch:
                                                    useAppStore.getState().operationEpoch + 1,
                                                currentStep: 'connection',
                                                isUninstalling: false,
                                                isRestoreing: false,
                                                installStatus: 'idle',
                                                error: null,
                                            });
                                        }}
                                    >
                                        {t('management.reinstallTitle')}
                                    </ActionButton>
                                </div>
                            )}

                        <div className="management-screen__action-card">
                            <div>
                                <Text block weight="semibold">
                                    {t('management.modeTitle')}
                                </Text>
                                <Text block>{t('management.modeDescription')}</Text>
                            </div>
                            <div className="management-screen__mode-controls">
                                <SelectControl
                                    value={mode}
                                    label={t('management.startupMode')}
                                    options={(['interface', 'hidden', 'none'] as const).map(
                                        (value) => ({
                                            value,
                                            label: t(`management.modes.${value}`),
                                        })
                                    )}
                                    disabled={!inspection.actions.startupMode || active !== null}
                                    onChange={(value) =>
                                        setDraft({
                                            confirmed: inspection.startupMode,
                                            value: value as StartupMode,
                                        })
                                    }
                                />
                                <ActionButton
                                    appearance="primary"
                                    disabled={
                                        !inspection.actions.startupMode ||
                                        mode === inspection.startupMode ||
                                        active !== null
                                    }
                                    onClick={() =>
                                        void run('mode', () =>
                                            setStartupMode(inspection.deviceSerial, mode)
                                        )
                                    }
                                >
                                    {t('management.applyMode')}
                                </ActionButton>
                            </div>
                        </div>

                        <div className="management-screen__action-card">
                            <div>
                                <Text block weight="semibold">
                                    {t('management.restoreTitle')}
                                </Text>
                                <Text block>{t('management.restoreDescription')}</Text>
                            </div>
                            <Dialog>
                                <DialogTrigger disableButtonEnhancement>
                                    <ActionButton
                                        disabled={!inspection.actions.restore || active !== null}
                                    >
                                        {t('common.restore')}
                                    </ActionButton>
                                </DialogTrigger>
                                <DialogSurface>
                                    <DialogBody>
                                        <DialogTitle>
                                            {t('management.restoreConfirmTitle')}
                                        </DialogTitle>
                                        <DialogContent>
                                            {t('management.restoreConfirm')}
                                        </DialogContent>
                                        <DialogActions>
                                            <DialogTrigger disableButtonEnhancement>
                                                <ActionButton appearance="secondary">
                                                    {t('common.cancel')}
                                                </ActionButton>
                                            </DialogTrigger>
                                            <DialogTrigger disableButtonEnhancement>
                                                <ActionButton
                                                    appearance="primary"
                                                    onClick={() =>
                                                        void run('restore', () =>
                                                            runRestore(inspection.deviceSerial)
                                                        )
                                                    }
                                                >
                                                    {t('common.restore')}
                                                </ActionButton>
                                            </DialogTrigger>
                                        </DialogActions>
                                    </DialogBody>
                                </DialogSurface>
                            </Dialog>
                        </div>

                        <div className="management-screen__action-card">
                            <div>
                                <Text block weight="semibold">
                                    {t('management.logsTitle')}
                                </Text>
                                <Text block>{t('management.logsDescription')}</Text>
                            </div>
                            <ActionButton
                                icon={<ArrowDownload24Regular />}
                                disabled={active !== null}
                                onClick={() =>
                                    void run('logs', () => downloadLogs(inspection.deviceSerial))
                                }
                            >
                                {t('logs.download')}
                            </ActionButton>
                        </div>

                        <div className="management-screen__action-card">
                            <div>
                                <Text block weight="semibold">
                                    {t('management.uninstallTitle')}
                                </Text>
                                <Text block>{t('management.uninstallDescription')}</Text>
                            </div>
                            <Dialog>
                                <DialogTrigger disableButtonEnhancement>
                                    <ActionButton
                                        disabled={!inspection.actions.uninstall || active !== null}
                                    >
                                        {t('common.uninstall')}
                                    </ActionButton>
                                </DialogTrigger>
                                <DialogSurface>
                                    <DialogBody>
                                        <DialogTitle>
                                            {t('management.uninstallConfirmTitle')}
                                        </DialogTitle>
                                        <DialogContent>
                                            {t('management.uninstallConfirm')}
                                        </DialogContent>
                                        <DialogActions>
                                            <DialogTrigger disableButtonEnhancement>
                                                <ActionButton appearance="secondary">
                                                    {t('common.cancel')}
                                                </ActionButton>
                                            </DialogTrigger>
                                            <DialogTrigger disableButtonEnhancement>
                                                <ActionButton
                                                    appearance="primary"
                                                    onClick={() =>
                                                        void run('uninstall', () =>
                                                            runUninstall(inspection.deviceSerial)
                                                        )
                                                    }
                                                >
                                                    {t('common.uninstall')}
                                                </ActionButton>
                                            </DialogTrigger>
                                        </DialogActions>
                                    </DialogBody>
                                </DialogSurface>
                            </Dialog>
                        </div>
                    </section>
                </div>
            </WizardLayout>
        </div>
    );
}
