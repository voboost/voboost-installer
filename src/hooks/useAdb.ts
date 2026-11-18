import { useState, useEffect, useCallback, useRef } from 'react';
import { getDevices, startAdbServer } from '../services/adb';
import type { AdbDevice } from '../types/adb';

const POLL_INTERVAL = 2000; // 2 seconds

export function useAdbDevices() {
    const [devices, setDevices] = useState<AdbDevice[]>([]);
    const [isPolling, setIsPolling] = useState(false);
    const [hasPolled, setHasPolled] = useState(false);
    const [error, setError] = useState<string | null>(null);

    // Refs to prevent race conditions
    const isPollingRef = useRef(false);
    const isMountedRef = useRef(true);

    const startPolling = useCallback(async () => {
        setIsPolling(true);
        setHasPolled(false);
        isPollingRef.current = true;
        setError(null);

        try {
            await startAdbServer();
        } catch {
            if (isMountedRef.current) {
                setError('Failed to start ADB server');
                setIsPolling(false);
                setHasPolled(true);
                isPollingRef.current = false;
            }
            return;
        }
    }, []);

    const stopPolling = useCallback(() => {
        setIsPolling(false);
        isPollingRef.current = false;
    }, []);

    useEffect(() => {
        isMountedRef.current = true;
        return () => {
            isMountedRef.current = false;
        };
    }, []);

    useEffect(() => {
        if (!isPolling) return;

        let isPollInProgress = false;

        const poll = async () => {
            if (isPollInProgress || !isPollingRef.current) return;

            isPollInProgress = true;
            try {
                const deviceList = await getDevices();
                if (isMountedRef.current && isPollingRef.current) {
                    setDevices(deviceList);
                    setError(null);
                }
            } catch {
                if (isMountedRef.current && isPollingRef.current) {
                    setError('Failed to get devices');
                }
            } finally {
                if (isMountedRef.current && isPollingRef.current) setHasPolled(true);
                isPollInProgress = false;
            }
        };

        poll();
        const interval = setInterval(poll, POLL_INTERVAL);

        return () => {
            clearInterval(interval);
            isPollInProgress = false;
        };
    }, [isPolling]);

    const readyDevices = devices.filter((device) => device.state === 'device');
    // Never select an implicit first target. Rust repeats this exact-one check
    // immediately before the first privileged mutation.
    const connectedDevice = readyDevices.length === 1 ? readyDevices[0] : undefined;
    const unauthorizedDevice = devices.find((d) => d.state === 'unauthorized');
    const deviceSelectionError =
        readyDevices.length > 1
            ? `Multiple authorized devices connected (${readyDevices
                  .map((device) => device.serial)
                  .join(', ')})`
            : null;

    return {
        devices,
        connectedDevice,
        unauthorizedDevice,
        isPolling,
        hasPolled,
        error: error ?? deviceSelectionError,
        startPolling,
        stopPolling,
    };
}
