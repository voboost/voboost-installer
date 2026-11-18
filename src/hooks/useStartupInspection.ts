import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { inspectInstallerStartup } from '../services/management';
import { useAppStore } from '../store';
import type { StartupInspection } from '../types/management';
import { useAdbDevices } from './useAdb';

export interface StartupInspectionState {
    ready: boolean;
    inspection: StartupInspection | null;
    diagnostic: string | null;
    refresh: () => Promise<void>;
}

function boundedError(error: unknown): string {
    const raw = error instanceof Error ? error.message : String(error);
    const clean = [...raw]
        .map((character) => (character < ' ' || character === '\u007f' ? ' ' : character))
        .join('')
        .trim();
    return clean.slice(0, 512) || 'Device inspection failed.';
}

export function useStartupInspection(): StartupInspectionState {
    const {
        connectedDevice,
        error: adbError,
        hasPolled,
        startPolling,
        stopPolling,
    } = useAdbDevices();
    const [snapshot, setSnapshot] = useState<{
        serial: string;
        epoch: number;
        data: StartupInspection;
    } | null>(null);
    const [diagnostic, setDiagnostic] = useState<{
        serial: string | undefined;
        epoch: number;
        value: string | null;
    } | null>(null);
    const [probing, setProbing] = useState(true);
    const sequence = useRef(0);
    const mounted = useRef(false);
    const currentSerial = useRef<string | undefined>(undefined);
    const connectedSerial = connectedDevice?.serial;
    const [identity, setIdentity] = useState({ serial: connectedSerial, epoch: 0 });
    if (identity.serial !== connectedSerial) {
        setIdentity({ serial: connectedSerial, epoch: identity.epoch + 1 });
    }

    useLayoutEffect(() => {
        currentSerial.current = connectedSerial;
        ++sequence.current;
    }, [connectedSerial]);

    useEffect(() => {
        mounted.current = true;
        void startPolling();
        return () => {
            mounted.current = false;
            stopPolling();
        };
    }, [startPolling, stopPolling]);

    useEffect(() => {
        useAppStore.getState().setConnectedDevice(connectedDevice ?? null);
    }, [connectedDevice]);

    const refresh = useCallback(async () => {
        if (!mounted.current || currentSerial.current !== connectedSerial) return;
        if (!connectedSerial) {
            // Absence of a serial also advances the epoch: an in-flight
            // inspection for the disconnected device must never publish its
            // stale result back into an empty/absent context (I1). The
            // existing snapshot is cleared, not retained.
            ++sequence.current;
            setSnapshot(null);
            setDiagnostic({ serial: connectedSerial, epoch: identity.epoch, value: adbError });
            setProbing(false);
            return;
        }
        const current = ++sequence.current;
        // Retain the serial this epoch belongs to so a late completion
        // can never publish a snapshot captured under a different target
        // identity even if the sequence checks tied.
        const epochSerial = connectedSerial;
        setProbing(true);
        setSnapshot(null);
        setDiagnostic(null);
        try {
            const result = await inspectInstallerStartup(epochSerial);
            if (result.deviceSerial !== epochSerial)
                throw new Error('Inspection returned a different device identity.');
            if (
                mounted.current &&
                current === sequence.current &&
                currentSerial.current === epochSerial
            ) {
                setSnapshot({ serial: epochSerial, epoch: identity.epoch, data: result });
            }
        } catch (error) {
            if (mounted.current && current === sequence.current) {
                setSnapshot(null);
                setDiagnostic({
                    serial: epochSerial,
                    epoch: identity.epoch,
                    value: boundedError(error),
                });
            }
        } finally {
            if (mounted.current && current === sequence.current) setProbing(false);
        }
    }, [adbError, connectedSerial, identity.epoch]);

    useEffect(() => {
        if (hasPolled) queueMicrotask(() => void refresh());
    }, [connectedSerial, hasPolled, refresh]);

    const inspection =
        snapshot &&
        identity.serial === connectedSerial &&
        snapshot.serial === connectedSerial &&
        snapshot.epoch === identity.epoch
            ? snapshot.data
            : null;
    const currentDiagnostic =
        diagnostic &&
        identity.serial === connectedSerial &&
        diagnostic.serial === connectedSerial &&
        diagnostic.epoch === identity.epoch
            ? diagnostic.value
            : null;
    return {
        ready:
            hasPolled &&
            ((!connectedSerial && !probing) || inspection !== null || currentDiagnostic !== null),
        inspection,
        diagnostic: currentDiagnostic,
        refresh,
    };
}
