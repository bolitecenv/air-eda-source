import type { ProjectInfo } from './ProjectSettings';
export function outputName(id: string, name?: string, info?: ProjectInfo) {
  if (!info?.product_number && !info?.revision) return id;
  const safe = [info.product_number || name || id, info.revision]
    .filter(Boolean)
    .join('-')
    .replace(/[^\p{L}\p{N}._-]+/gu, '-')
    .replace(/^[-.]+|[-.]+$/g, '');
  return Array.from(safe).slice(0, 65).join('') || id;
}
