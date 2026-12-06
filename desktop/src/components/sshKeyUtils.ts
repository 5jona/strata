import type { LocalSshPublicKey } from '../types/device.ts';

/** Extracts `<algorithm> <base64>` canonical key material, ignoring comments and whitespace. */
export function canonicalPubkeyMaterial(line: string): string {
  const parts = line.trim().split(/\s+/);
  if (parts.length >= 2 && parts[0] && parts[1]) {
    return `${parts[0]} ${parts[1]}`;
  }
  return line.trim();
}

/** Resolves human-readable origin badges (`本机`, `WSL (<distro>)`) for a discovered key. */
export function resolveKeySources(item: LocalSshPublicKey): string[] {
  if (item.sources && item.sources.length > 0) return item.sources;
  if (item.source) return [item.source];
  return ['本机'];
}

/** Deduplicates discovered SSH public keys by canonical key material, merging source badges. */
export function deduplicateLocalSshKeys(keys: LocalSshPublicKey[]): LocalSshPublicKey[] {
  const byMaterial = new Map<string, LocalSshPublicKey>();
  for (const item of keys) {
    const material = canonicalPubkeyMaterial(item.publicKey);
    const existing = byMaterial.get(material);
    if (!existing) {
      byMaterial.set(material, {
        ...item,
        sources: resolveKeySources(item),
      });
      continue;
    }
    const mergedSources = Array.from(
      new Set([...resolveKeySources(existing), ...resolveKeySources(item)]),
    );
    byMaterial.set(material, {
      ...existing,
      recommended: existing.recommended || item.recommended,
      sources: mergedSources,
    });
  }
  return Array.from(byMaterial.values());
}
