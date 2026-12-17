export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  if (unit === 0) return `${Math.round(bytes)} B`;
  return `${value.toFixed(value >= 100 ? 0 : 1)} ${units[unit]}`;
}

export function formatCount(n: number): string {
  return Number.isFinite(n) ? n.toLocaleString('id-ID') : '-';
}

export function formatDuration(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(2)} dtk`;
  const minutes = Math.floor(ms / 60_000);
  const seconds = Math.round((ms % 60_000) / 1000);
  return `${minutes} mnt ${seconds} dtk`;
}

export function formatTime(unixSeconds: number): string {
  if (!unixSeconds) return '-';
  try {
    return new Date(unixSeconds * 1000).toLocaleString('id-ID', {
      dateStyle: 'medium',
      timeStyle: 'short',
    });
  } catch {
    return '-';
  }
}

export function usedPercent(totalBytes: number, freeBytes: number): number {
  if (totalBytes <= 0) return 0;
  return Math.min(100, Math.max(0, ((totalBytes - freeBytes) / totalBytes) * 100));
}

export function driveTypeLabel(driveType: string): string {
  switch (driveType) {
    case 'fixed':
      return 'Lokal';
    case 'removable':
      return 'Removable';
    case 'network':
      return 'Jaringan';
    case 'cd_rom':
      return 'CD/DVD';
    case 'ram_disk':
      return 'RAM';
    default:
      return 'Lainnya';
  }
}
