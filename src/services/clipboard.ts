import { invoke } from '@tauri-apps/api/core';

/** Write text through the single clipboard command granted by the GUI ACL. */
export async function writeClipboardText(text: string): Promise<void> {
    await invoke('copy_text', { text });
}
