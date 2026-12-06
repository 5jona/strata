import { useTheme } from '@gojona/ui';
import { useCallback, useEffect, useRef, useState } from 'react';
import { tauriDeviceBridge } from '../transport/tauriBridge.ts';
import type { WindowMaterial, WindowMaterialCapabilities } from '../types/device.ts';

const MATERIAL_STORAGE_KEY = 'strata-desktop:window-material:v2';

const DEFAULT_CAPABILITIES: WindowMaterialCapabilities = {
  platform: 'browser',
  nativeGlassSupported: false,
  defaultMaterial: 'solid',
  supportedMaterials: ['solid'],
};

function readStoredMaterial(): WindowMaterial | null {
  if (typeof window === 'undefined') return null;
  try {
    const raw = window.localStorage.getItem(MATERIAL_STORAGE_KEY);
    if (raw === 'mica' || raw === 'acrylic' || raw === 'solid') return raw;
  } catch {
    // Ignore storage read error
  }
  return null;
}

function writeStoredMaterial(material: WindowMaterial): void {
  if (typeof window === 'undefined') return;
  try {
    window.localStorage.setItem(MATERIAL_STORAGE_KEY, material);
  } catch {
    // Ignore storage write error
  }
}

/**
 * Coordinates cross-platform native window glass effects (Windows Acrylic/Mica, macOS Vibrancy,
 * Linux standalone frosted glass) with `@gojona/ui` ThemeProvider `surfaceMode` and `resolvedScheme`.
 */
export function useWindowMaterial() {
  const { resolvedScheme, setSurfaceMode } = useTheme();
  const resolvedSchemeRef = useRef(resolvedScheme);
  resolvedSchemeRef.current = resolvedScheme;

  const [capabilities, setCapabilities] =
    useState<WindowMaterialCapabilities>(DEFAULT_CAPABILITIES);
  const [material, setMaterialState] = useState<WindowMaterial>('solid');
  const [initialized, setInitialized] = useState(false);

  const applyMaterial = useCallback(
    async (requested: WindowMaterial, persist = true) => {
      try {
        const effective = await tauriDeviceBridge.setWindowMaterial(
          requested,
          resolvedSchemeRef.current,
        );
        setMaterialState(effective);
        if (persist) writeStoredMaterial(effective);
        const useNativeGlass = effective !== 'solid';
        setSurfaceMode(useNativeGlass ? 'native-glass' : 'standalone');
        if (typeof document !== 'undefined') {
          document.documentElement.dataset.windowMaterial = effective;
        }
      } catch {
        setMaterialState('solid');
        setSurfaceMode('standalone');
        if (typeof document !== 'undefined') {
          document.documentElement.dataset.windowMaterial = 'solid';
        }
      } finally {
        setInitialized(true);
      }
    },
    [setSurfaceMode],
  );

  useEffect(() => {
    let active = true;
    void tauriDeviceBridge
      .getWindowMaterialCapabilities()
      .then((caps) => {
        if (!active) return;
        setCapabilities(caps);
        if (!caps.nativeGlassSupported) {
          setMaterialState('solid');
          setSurfaceMode('standalone');
          setInitialized(true);
          if (typeof document !== 'undefined') {
            document.documentElement.dataset.windowMaterial = 'solid';
          }
          return;
        }
        const stored = readStoredMaterial();
        const initial =
          stored && caps.supportedMaterials.includes(stored) ? stored : caps.defaultMaterial;
        void applyMaterial(initial, false);
      })
      .catch(() => {
        if (!active) return;
        setSurfaceMode('standalone');
        setInitialized(true);
      });
    return () => {
      active = false;
    };
  }, [applyMaterial, setSurfaceMode]);

  useEffect(() => {
    if (!initialized || !capabilities.nativeGlassSupported) return;
    void tauriDeviceBridge.setWindowMaterial(material, resolvedScheme).catch(() => {});
  }, [capabilities.nativeGlassSupported, initialized, material, resolvedScheme]);

  return {
    capabilities,
    material,
    setMaterial: (next: WindowMaterial) => void applyMaterial(next, true),
  };
}
