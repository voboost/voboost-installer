// @vitest-environment jsdom

import { renderHook, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { usePlatform } from '../src/hooks/usePlatform';

const platform = vi.hoisted(() => ({
    getOs: vi.fn(),
    getPlatformOverride: vi.fn(),
    hasUsbTypeC: vi.fn(),
    platformInfoFromOverride: vi.fn((value) => ({
        platform: value.family,
        hasUsbC: value.generation === 'new',
    })),
}));

vi.mock('../src/services/platform', () => platform);

describe('usePlatform closed detection', () => {
    beforeEach(() => {
        vi.resetAllMocks();
        platform.platformInfoFromOverride.mockImplementation((value) => ({
            platform: value.family,
            hasUsbC: value.generation === 'new',
        }));
    });

    it('uses an explicit validated override without probing host USB', async () => {
        const override = { family: 'linux', generation: 'new' } as const;
        platform.getPlatformOverride.mockResolvedValue(override);

        const { result } = renderHook(() => usePlatform());

        await waitFor(() => expect(result.current.platform).toBe('linux'));
        expect(result.current.hasUsbC).toBe(true);
        expect(result.current.error).toBeNull();
        expect(platform.platformInfoFromOverride).toHaveBeenCalledWith(override);
        expect(platform.getOs).not.toHaveBeenCalled();
        expect(platform.hasUsbTypeC).not.toHaveBeenCalled();
    });

    it('detects the host only when no override was supplied', async () => {
        platform.getPlatformOverride.mockResolvedValue(null);
        platform.getOs.mockReturnValue('macos');
        platform.hasUsbTypeC.mockResolvedValue(false);

        const { result } = renderHook(() => usePlatform());

        await waitFor(() => expect(result.current.hasUsbC).toBe(false));
        expect(result.current.platform).toBe('macos');
        expect(result.current.error).toBeNull();
        expect(platform.getOs).toHaveBeenCalledOnce();
        expect(platform.hasUsbTypeC).toHaveBeenCalledOnce();
    });

    it.each([
        [new Error('unsupported platform'), 'unsupported platform'],
        ['malformed override', 'malformed override'],
    ])('keeps detection failures visible without choosing a fallback', async (failure, message) => {
        platform.getPlatformOverride.mockRejectedValue(failure);

        const { result } = renderHook(() => usePlatform());

        await waitFor(() => expect(result.current.error).toBe(message));
        expect(result.current.platform).toBeNull();
        expect(result.current.hasUsbC).toBeNull();
        expect(platform.getOs).not.toHaveBeenCalled();
    });
});
