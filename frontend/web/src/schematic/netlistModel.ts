export type NetlistPin = {
  token: string;
  componentId: string;
  refdes: string;
  value: string;
  pinNumber: string;
  label: string;
};

export type NetlistEntry = {
  name: string;
  pinCount: number;
  resolvedPins: NetlistPin[];
  connections: Array<{ from: string; to: string }>;
};

export function normalizeOpenedNetNames(entries: NetlistEntry[], previous: string[]): string[] {
  const valid = new Set(entries.map((entry) => entry.name));
  const kept = previous.filter((name) => valid.has(name));
  if (kept.length > 0) {
    return kept;
  }
  if (entries[0]) {
    return [entries[0].name];
  }
  return [];
}
