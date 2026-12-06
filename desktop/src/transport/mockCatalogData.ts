import type { DistroEntry, ToolVersionOption } from '../types/protocol.ts';

const MB = 1024 * 1024;

export const MOCK_DISTRO_CATALOG: DistroEntry[] = [
  {
    id: 'ubuntu:noble:arm64:default',
    os: 'Ubuntu',
    release: 'noble',
    releaseTitle: '24.04 LTS (Noble)',
    arch: 'arm64',
    variant: 'default',
    version: '20261120',
    sizeBytes: 128 * MB,
    sha256: 'a8d9e1f2c3b4a5968778695a4b3c2d1e0f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c',
    downloadUrl:
      'https://mirrors.tuna.tsinghua.edu.cn/lxc-images/images/ubuntu/noble/arm64/default/rootfs.tar.xz',
  },
  {
    id: 'debian:bookworm:arm64:default',
    os: 'Debian',
    release: 'bookworm',
    releaseTitle: '12 (Bookworm)',
    arch: 'arm64',
    variant: 'default',
    version: '20261120',
    sizeBytes: 96 * MB,
    sha256: 'b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2d1e0f9a8b7c6',
    downloadUrl:
      'https://mirrors.tuna.tsinghua.edu.cn/lxc-images/images/debian/bookworm/arm64/default/rootfs.tar.xz',
  },
  {
    id: 'alpine:3.21:arm64:default',
    os: 'Alpine',
    release: '3.21',
    releaseTitle: '3.21',
    arch: 'arm64',
    variant: 'default',
    version: '20261120',
    sizeBytes: 4 * MB,
    sha256: 'c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2d1e0f9a8b7c6d5',
    downloadUrl:
      'https://mirrors.tuna.tsinghua.edu.cn/lxc-images/images/alpine/3.21/arm64/default/rootfs.tar.xz',
  },
  {
    id: 'archlinux:current:arm64:default',
    os: 'Arch Linux',
    release: 'current',
    releaseTitle: 'Arch Linux ARM (Rolling)',
    arch: 'arm64',
    variant: 'default',
    version: '20261120',
    sizeBytes: 174 * MB,
    sha256: 'd5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2d1e0f9a8b7c6d5e4',
    downloadUrl:
      'https://mirrors.tuna.tsinghua.edu.cn/lxc-images/images/archlinux/current/arm64/default/rootfs.tar.xz',
  },
];

const ver = (
  version: string,
  createdAt: string,
  installed = false,
  active = false,
  prerelease = false,
): ToolVersionOption => ({ version, createdAt, installed, active, prerelease });

export const MOCK_TOOL_VERSIONS_MAP: Record<string, ToolVersionOption[]> = {
  python: [
    ver('3.14.0a5', '2026-11-18', false, false, true),
    ver('3.13.2', '2026-11-10'),
    ver('3.12.9', '2026-10-20', true, true),
    ver('3.11.11', '2026-09-14', true),
  ],
  node: [
    ver('24.0.0-rc.1', '2026-11-15', false, false, true),
    ver('22.14.0', '2026-11-05'),
    ver('22.12.0', '2026-10-01', true, true),
    ver('20.19.0', '2026-09-01'),
  ],
  uv: [ver('0.9.12', '2026-11-19', true, true), ver('0.9.4', '2026-10-12')],
};
