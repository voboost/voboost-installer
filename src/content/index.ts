import { html as welcomeEn } from '../../content/1-welcome-en.md';
import { html as welcomeRu } from '../../content/1-welcome-ru.md';
import { html as connectionEn } from '../../content/4-connection-en.md';
import { html as connectionRu } from '../../content/4-connection-ru.md';
import { html as connectionStep1WinNewEn } from '../../content/4-connection-step1-win-new-en.md';
import { html as connectionStep1WinNewRu } from '../../content/4-connection-step1-win-new-ru.md';
import { html as connectionStep1WinOldEn } from '../../content/4-connection-step1-win-old-en.md';
import { html as connectionStep1WinOldRu } from '../../content/4-connection-step1-win-old-ru.md';
import { html as connectionStep1MacNewEn } from '../../content/4-connection-step1-mac-new-en.md';
import { html as connectionStep1MacNewRu } from '../../content/4-connection-step1-mac-new-ru.md';
import { html as connectionStep1MacOldEn } from '../../content/4-connection-step1-mac-old-en.md';
import { html as connectionStep1MacOldRu } from '../../content/4-connection-step1-mac-old-ru.md';
import { html as connectionStep1LinuxNewEn } from '../../content/4-connection-step1-linux-new-en.md';
import { html as connectionStep1LinuxNewRu } from '../../content/4-connection-step1-linux-new-ru.md';
import { html as connectionStep1LinuxOldEn } from '../../content/4-connection-step1-linux-old-en.md';
import { html as connectionStep1LinuxOldRu } from '../../content/4-connection-step1-linux-old-ru.md';
import { html as connectionStep2En } from '../../content/4-connection-step2-en.md';
import { html as connectionStep2Ru } from '../../content/4-connection-step2-ru.md';
import { html as connectionStep3En } from '../../content/4-connection-step3-en.md';
import { html as connectionStep3Ru } from '../../content/4-connection-step3-ru.md';
import { html as installEn } from '../../content/5-install-en.md';
import { html as installRu } from '../../content/5-install-ru.md';
import { html as uninstallEn } from '../../content/5-uninstall-en.md';
import { html as uninstallRu } from '../../content/5-uninstall-ru.md';
import { html as restoreEn } from '../../content/5-restore-en.md';
import { html as restoreRu } from '../../content/5-restore-ru.md';
import { html as completeEn } from '../../content/6-complete-en.md';
import { html as completeRu } from '../../content/6-complete-ru.md';
import { html as uninstallCompleteEn } from '../../content/6-uninstall-complete-en.md';
import { html as uninstallCompleteRu } from '../../content/6-uninstall-complete-ru.md';
import { html as restoreCompleteEn } from '../../content/6-restore-complete-en.md';
import { html as restoreCompleteRu } from '../../content/6-restore-complete-ru.md';
import type { PlatformType } from '../services/platform';

import cableLight from '../assets/images/connection-step1-cable-a-a-light.webp?url&no-inline';
import cableDark from '../assets/images/connection-step1-cable-a-a-dark.webp?url&no-inline';
import cablesLight from '../assets/images/connection-step1-cable-a-a-and-c-a-light.webp?url&no-inline';
import cablesDark from '../assets/images/connection-step1-cable-a-a-and-c-a-dark.webp?url&no-inline';
import adapterLight from '../assets/images/connection-step1-cable-a-a-and-adapter-light.webp?url&no-inline';
import adapterDark from '../assets/images/connection-step1-cable-a-a-and-adapter-dark.webp?url&no-inline';
import freeA9Light from '../assets/images/connection-step2-free-a9-light.webp?url&no-inline';
import freeA9Dark from '../assets/images/connection-step2-free-a9-dark.webp?url&no-inline';
import freeA11Light from '../assets/images/connection-step2-free-a11-light.webp?url&no-inline';
import freeA11Dark from '../assets/images/connection-step2-free-a11-dark.webp?url&no-inline';
import systemLight from '../assets/images/connection-step3-system-light.webp?url&no-inline';
import systemDark from '../assets/images/connection-step3-system-dark.webp?url&no-inline';

const illustrations: Record<string, { light: string; dark: string }> = {
    '/connection-step1-cable-a-a.svg': { light: cableLight, dark: cableDark },
    '/connection-step1-cable-a-a-and-c-a.svg': { light: cablesLight, dark: cablesDark },
    '/connection-step1-cable-a-a-and-adapter.svg': { light: adapterLight, dark: adapterDark },
    '/connection-step2-free-a9.png': { light: freeA9Light, dark: freeA9Dark },
    '/connection-step2-free-a11.png': { light: freeA11Light, dark: freeA11Dark },
};

function resolveIllustrations(html: string): string {
    return html.replace(/<img\b[^>]*src="([^"]+)"[^>]*>/g, (image, source: string) => {
        const system = source === '/connection-step3-system.png';
        const illustration = system
            ? { light: systemLight, dark: systemDark }
            : illustrations[source];
        if (!illustration) return image;
        return `<picture class="${system ? 'connection-system' : 'connection-illustration'}"><source media="(prefers-color-scheme: dark)" srcset="${illustration.dark}">${image.replace(`src="${source}"`, `src="${illustration.light}"`)}</picture>`;
    });
}

export const content = {
    welcome: { en: welcomeEn, ru: welcomeRu },
    connection: { en: connectionEn, ru: connectionRu },
    connectionStep2: {
        en: resolveIllustrations(connectionStep2En),
        ru: resolveIllustrations(connectionStep2Ru),
    },
    connectionStep3: {
        en: resolveIllustrations(connectionStep3En),
        ru: resolveIllustrations(connectionStep3Ru),
    },
    connectionStep1WinNew: {
        en: resolveIllustrations(connectionStep1WinNewEn),
        ru: resolveIllustrations(connectionStep1WinNewRu),
    },
    connectionStep1WinOld: {
        en: resolveIllustrations(connectionStep1WinOldEn),
        ru: resolveIllustrations(connectionStep1WinOldRu),
    },
    connectionStep1MacNew: {
        en: resolveIllustrations(connectionStep1MacNewEn),
        ru: resolveIllustrations(connectionStep1MacNewRu),
    },
    connectionStep1MacOld: {
        en: resolveIllustrations(connectionStep1MacOldEn),
        ru: resolveIllustrations(connectionStep1MacOldRu),
    },
    connectionStep1LinuxNew: {
        en: resolveIllustrations(connectionStep1LinuxNewEn),
        ru: resolveIllustrations(connectionStep1LinuxNewRu),
    },
    connectionStep1LinuxOld: {
        en: resolveIllustrations(connectionStep1LinuxOldEn),
        ru: resolveIllustrations(connectionStep1LinuxOldRu),
    },
    install: { en: installEn, ru: installRu },
    uninstall: { en: uninstallEn, ru: uninstallRu },
    restore: { en: restoreEn, ru: restoreRu },
    complete: { en: completeEn, ru: completeRu },
    uninstallComplete: { en: uninstallCompleteEn, ru: uninstallCompleteRu },
    restoreComplete: { en: restoreCompleteEn, ru: restoreCompleteRu },
} as const;

export type ContentKey = keyof typeof content;

export function getContent(key: ContentKey, language: string): string {
    const entry = content[key];
    return (entry as Record<string, string>)[language] ?? (entry as Record<string, string>).en;
}

export function getConnectionStep1Content(
    platform: PlatformType,
    hasUsbC: boolean,
    language: string
): string {
    // Determine the appropriate content key based on platform and USB-C capability
    let contentKey: ContentKey;

    switch (platform) {
        case 'macos':
            contentKey = hasUsbC ? 'connectionStep1MacNew' : 'connectionStep1MacOld';
            break;
        case 'linux':
            contentKey = hasUsbC ? 'connectionStep1LinuxNew' : 'connectionStep1LinuxOld';
            break;
        case 'windows':
            contentKey = hasUsbC ? 'connectionStep1WinNew' : 'connectionStep1WinOld';
            break;
        default:
            throw new Error(`Unsupported platform variant: ${String(platform)}`);
    }

    return getContent(contentKey, language);
}
