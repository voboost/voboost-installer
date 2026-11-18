import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { inspectDeviceCompatibility, type DeviceCompatibility } from '../services/compatibility';

// The UI observation is informational. Next must perform a fresh inspection;
// a cached result never grants permission to advance.
export function useDeviceCompatibility(serial: string | undefined, connected: boolean) {
    const [session, setSession] = useState({ serial, connected, epoch: 0 });
    if (session.serial !== serial || session.connected !== connected)
        setSession({ serial, connected, epoch: session.epoch + 1 });
    const [observation, setObservation] = useState<{
        serial: string;
        epoch: number;
        result?: DeviceCompatibility;
        error?: string;
    }>();
    const current = useRef({ serial, connected, epoch: session.epoch });
    useLayoutEffect(() => {
        current.current = { serial, connected, epoch: session.epoch };
    }, [serial, connected, session.epoch]);
    useEffect(() => {
        if (!serial || !connected) return;
        const epoch = session.epoch;
        let active = true;
        const fresh = () =>
            active &&
            current.current.connected &&
            current.current.serial === serial &&
            current.current.epoch === epoch;
        void inspectDeviceCompatibility(serial)
            .then((result) => {
                if (fresh()) setObservation({ serial, epoch, result });
            })
            .catch((error: unknown) => {
                if (fresh())
                    setObservation({
                        serial,
                        epoch,
                        error: error instanceof Error ? error.message : String(error),
                    });
            });
        return () => {
            active = false;
        };
    }, [serial, connected, session.epoch]);
    return connected &&
        serial &&
        session.serial === serial &&
        session.connected === connected &&
        observation?.serial === serial &&
        observation.epoch === session.epoch
        ? observation
        : undefined;
}
