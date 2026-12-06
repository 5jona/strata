/**
 * Barrel re-exporting generated Strata contract types and canonical kernel diagnostic mounts.
 */
import type { BindMount } from './generated/configTypes.ts';
import { KERNEL_DIAG_PATHS } from './generated/constants.ts';

export * from './generated/configTypes.ts';
export * from './generated/constants.ts';
export * from './generated/rpc.ts';
export * from './generated/runtimeTypes.ts';

/** Canonical opt-in read-only kernel diagnostic bind mounts. */
export const KERNEL_DIAG_MOUNTS: readonly BindMount[] = [
  { hostPath: KERNEL_DIAG_PATHS.PSTORE, containerPath: KERNEL_DIAG_PATHS.PSTORE, readOnly: true },
  { hostPath: KERNEL_DIAG_PATHS.TRACING, containerPath: KERNEL_DIAG_PATHS.TRACING, readOnly: true },
  { hostPath: KERNEL_DIAG_PATHS.BPF, containerPath: KERNEL_DIAG_PATHS.BPF, readOnly: true },
];
