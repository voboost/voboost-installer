import { useState, useEffect } from 'react';
import {
    getOs,
    hasUsbTypeC,
    getPlatformOverride,
    platformInfoFromOverride,
    type PlatformType,
} from '../services/platform';

export function usePlatform() {
    const [platform, setPlatform] = useState<PlatformType | null>(null);
    const [hasUsbC, setHasUsbC] = useState<boolean | null>(null);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => {
        async function fetchPlatformInfo() {
            try {
                // Check for CLI override first
                const override = await getPlatformOverride();
                if (override) {
                    const info = platformInfoFromOverride(override);
                    setPlatform(info.platform);
                    setHasUsbC(info.hasUsbC);
                    return;
                }

                // Real detection
                const osString = getOs();
                setPlatform(osString);

                const usbC = await hasUsbTypeC();
                setHasUsbC(usbC);
            } catch (failure) {
                setError(failure instanceof Error ? failure.message : String(failure));
            }
        }
        fetchPlatformInfo();
    }, []);

    return { platform, hasUsbC, error };
}
