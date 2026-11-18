import { useDeviceCompatibility } from '../../hooks/useDeviceCompatibility';
import { inspectDeviceCompatibility } from '../../services/compatibility';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useWizard } from 'react-use-wizard';
import {
    Button,
    Text,
    makeStyles,
    tokens,
    Spinner,
    MessageBar,
    MessageBarBody,
} from '@fluentui/react-components';
import { CheckmarkCircle24Filled, Warning24Regular } from '@fluentui/react-icons';
import { useTranslation } from 'react-i18next';
import { WizardLayout } from '../../components/WizardLayout';
import { LogControls } from '../../components/LogControls';
import { injectBemClasses } from '../../utils/injectBemClasses';
import '../../components/MarkdownBlock';
import { getContent, getConnectionStep1Content } from '../../content';
import { InstructionCarousel } from '../../components/InstructionCarousel';
import { useAppStore } from '../../store';
import { useAdbDevices, usePlatform } from '../../hooks';
import { useSharedStyles } from '../../styles/shared';

const useStyles = makeStyles({
    container: {
        display: 'flex',
        flexDirection: 'column',
    },
    statusSection: {
        marginTop: '24px',
        padding: '16px',
        backgroundColor: 'var(--colorNeutralBackground2)',
        borderRadius: '8px',
    },
    footer: {
        display: 'flex',
        justifyContent: 'space-between',
        width: '100%',
    },
});

export function ConnectionScreen() {
    const styles = useStyles();
    const sharedStyles = useSharedStyles();
    const { t } = useTranslation();
    const { nextStep, previousStep } = useWizard();
    const { platform, hasUsbC, error: platformError } = usePlatform();

    const { setConnectionStatus, setConnectedDevice, language, addLogEntry } = useAppStore();

    const content = getContent('connection', language);

    const { connectedDevice, unauthorizedDevice, error, startPolling, stopPolling } =
        useAdbDevices();

    // Instructions for connecting the device - loaded from MD files
    const step1Html =
        platform !== null && hasUsbC !== null
            ? injectBemClasses(
                  getConnectionStep1Content(platform, hasUsbC, language),
                  'page-content'
              )
            : null;
    const step2Html = injectBemClasses(getContent('connectionStep2', language), 'page-content');
    const step3Html = injectBemClasses(getContent('connectionStep3', language), 'page-content');

    const instructions = step1Html ? [step1Html, step2Html, step3Html] : [];

    useEffect(() => {
        startPolling();
        return () => {
            stopPolling();
        };
    }, [startPolling, stopPolling]);

    const compatibility = useDeviceCompatibility(
        connectedDevice?.serial,
        connectedDevice !== undefined && !error
    );
    const compatibilityPending = connectedDevice !== undefined && compatibility === undefined;
    const supported = compatibility?.result?.status === 'supported';
    const [advancing, setAdvancing] = useState(false);
    const [advanceError, setAdvanceError] = useState<string>();
    const session = useRef({ serial: connectedDevice?.serial, error, revision: 0 });
    useLayoutEffect(() => {
        session.current = {
            serial: connectedDevice?.serial,
            error,
            revision: session.current.revision + 1,
        };
        return () => {
            session.current = {
                serial: undefined,
                error: null,
                revision: session.current.revision + 1,
            };
        };
    }, [connectedDevice?.serial, error]);
    const activeAdvance = useRef(false);
    const advance = async () => {
        if (!connectedDevice || error || activeAdvance.current) return;
        const identity = session.current;
        activeAdvance.current = true;
        setAdvancing(true);
        setAdvanceError(undefined);
        try {
            // Never authorize navigation from cached facts. The backend repeats
            // exact-device selection around this fresh read-only OEM inspection.
            const result = await inspectDeviceCompatibility(connectedDevice.serial);
            if (session.current !== identity) return;
            if (result.status !== 'supported') {
                setAdvanceError(t('connection.unsupportedCompatibility'));
                return;
            }
            addLogEntry({ level: 'info', message: 'Proceeding to installation' });
            addLogEntry({ level: 'empty', message: '' });
            nextStep();
        } catch (failure) {
            if (session.current === identity)
                setAdvanceError(failure instanceof Error ? failure.message : String(failure));
        } finally {
            activeAdvance.current = false;
            setAdvancing(false);
        }
    };
    const connectionStatus = error
        ? 'error'
        : connectedDevice
          ? compatibilityPending
              ? 'searching'
              : supported
                ? 'connected'
                : 'error'
          : unauthorizedDevice
            ? 'unauthorized'
            : 'searching';

    useEffect(() => {
        setConnectedDevice(connectionStatus === 'connected' ? connectedDevice! : null);
        setConnectionStatus(connectionStatus);
    }, [connectedDevice, connectionStatus, setConnectionStatus, setConnectedDevice]);

    const previousEvent = useRef<string | null>(null);
    useEffect(() => {
        const event =
            connectionStatus === 'searching'
                ? 'searching'
                : JSON.stringify([
                      connectionStatus,
                      connectedDevice?.serial,
                      connectedDevice?.model,
                      connectedDevice?.product,
                      unauthorizedDevice?.serial,
                      error,
                      compatibility?.result?.status,
                      compatibility?.error,
                  ]);
        if (previousEvent.current === event) return;
        previousEvent.current = event;
        if (connectionStatus === 'searching') {
            addLogEntry({ level: 'info', message: 'Trying to connect to vehicle' });
        } else if (connectionStatus === 'connected' && connectedDevice) {
            addLogEntry({
                level: 'success',
                message: `Connected to vehicle: ${connectedDevice.model || connectedDevice.product}`,
            });
        } else if (connectionStatus === 'error') {
            addLogEntry({
                level: 'error',
                message:
                    !error && connectedDevice
                        ? `OEM compatibility not confirmed: ${compatibility?.result?.status ?? compatibility?.error ?? 'unknown'}`
                        : 'Connection error',
            });
        } else if (connectionStatus === 'unauthorized') {
            addLogEntry({
                level: 'info',
                message: 'Device found, waiting for USB debugging approval on screen',
            });
        }
    }, [connectionStatus, connectedDevice, unauthorizedDevice, error, compatibility, addLogEntry]);

    return (
        <WizardLayout
            footer={
                <div className={styles.footer}>
                    <div style={{ display: 'flex', gap: '8px' }}>
                        <Button size="large" onClick={() => previousStep()}>
                            {t('common.back', 'Back')}
                        </Button>
                        <LogControls diagnosticDeviceSerial={connectedDevice?.serial} />
                    </div>
                    <div className={sharedStyles.footerActions}>
                        <Button
                            appearance="primary"
                            size="large"
                            disabled={
                                connectionStatus !== 'connected' ||
                                advancing ||
                                platform === null ||
                                platformError !== null
                            }
                            onClick={() => void advance()}
                            className={sharedStyles.primaryButton}
                        >
                            {t('common.next', 'Next')}
                        </Button>
                    </div>
                </div>
            }
        >
            <div style={{ display: 'flex', flexDirection: 'column', flex: 1, height: '100%' }}>
                <div
                    dangerouslySetInnerHTML={{ __html: injectBemClasses(content, 'page-title') }}
                />

                {platformError ? (
                    <MessageBar intent="error">
                        <MessageBarBody>
                            {t('connection.platformError', { reason: platformError })}
                        </MessageBarBody>
                    </MessageBar>
                ) : instructions.length === 0 ? (
                    <Spinner label={t('connection.platformLoading')} />
                ) : (
                    <InstructionCarousel instructions={instructions} />
                )}

                {advanceError && (
                    <MessageBar intent="error">
                        <MessageBarBody>{advanceError}</MessageBarBody>
                    </MessageBar>
                )}
                {/* Connection Status Display */}
                <div className={styles.statusSection}>
                    {connectionStatus === 'searching' && (
                        <div style={{ display: 'flex', alignItems: 'center', gap: '12px' }}>
                            <Spinner size="small" />
                            <Text>
                                {compatibilityPending
                                    ? t('connection.checkingCompatibility')
                                    : t('connection.searching', 'Searching for device...')}
                            </Text>
                        </div>
                    )}
                    {connectionStatus === 'connected' && connectedDevice && (
                        <div
                            style={{
                                display: 'flex',
                                alignItems: 'center',
                                gap: '12px',
                                color: tokens.colorPaletteGreenForeground1,
                            }}
                        >
                            <CheckmarkCircle24Filled />
                            <Text weight="semibold">
                                {t('connection.connected', 'Connected')}:{' '}
                                {connectedDevice.model ||
                                    connectedDevice.product ||
                                    connectedDevice.serial}
                            </Text>
                        </div>
                    )}
                    {connectionStatus === 'unauthorized' && (
                        <div
                            style={{
                                display: 'flex',
                                alignItems: 'center',
                                gap: '12px',
                                color: tokens.colorPaletteYellowForeground1,
                            }}
                        >
                            <Warning24Regular />
                            <Text>
                                {t(
                                    'connection.unauthorized',
                                    'Device found. Please approve USB debugging on your vehicle screen.'
                                )}
                            </Text>
                        </div>
                    )}
                    {connectionStatus === 'error' && (
                        <div
                            style={{
                                display: 'flex',
                                alignItems: 'center',
                                gap: '12px',
                                color: tokens.colorPaletteRedForeground1,
                            }}
                        >
                            <Warning24Regular />
                            <Text>
                                {error ||
                                    compatibility?.error ||
                                    (connectedDevice && !supported
                                        ? t('connection.unsupportedCompatibility')
                                        : null) ||
                                    t(
                                        'connection.error',
                                        'Connection error or unrecognized device'
                                    )}
                            </Text>
                        </div>
                    )}
                </div>
            </div>
        </WizardLayout>
    );
}
