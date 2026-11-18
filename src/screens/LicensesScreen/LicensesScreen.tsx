import { useEffect, useState } from 'react';
import { FluentProvider, webDarkTheme, webLightTheme } from '@fluentui/react-components';
import { useDarkMode } from '../../hooks/useDarkMode';
import { readLicenseDocument } from '../../services/licenses';
import { licenseText } from '../../utils/licenseText';
import './LicensesScreen.css';

export function LicensesScreen({ name }: { name: string }) {
    const dark = useDarkMode();
    const [loaded, setLoaded] = useState<{ name: string; text: string; failed: boolean } | null>(
        null
    );
    const current = loaded?.name === name ? loaded : null;

    useEffect(() => {
        document.documentElement.lang = 'en';
        let cancelled = false;
        readLicenseDocument(name)
            .then((content) => {
                if (!cancelled)
                    setLoaded({ name, text: licenseText(name, content), failed: false });
            })
            .catch(() => {
                if (!cancelled) setLoaded({ name, text: '', failed: true });
            });
        return () => {
            cancelled = true;
        };
    }, [name]);

    return (
        <FluentProvider theme={dark ? webDarkTheme : webLightTheme} className="licenses-screen">
            {current?.failed && <p role="alert">Unable to read the packaged license document.</p>}
            <pre
                className="licenses-screen__document scrollbar"
                tabIndex={0}
                role="region"
                aria-label="Full license document"
                aria-busy={!current}
            >
                {current?.text ?? ''}
            </pre>
        </FluentProvider>
    );
}
