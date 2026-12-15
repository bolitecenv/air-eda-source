import { displayPreference } from './displayPreferences';

/// Which of a part's texts the canvas draws. Hiding the whole part is the
/// Parts layer's job; these only thin out the labels drawn over it.
export type PartTextVisibility = {
  refdes: boolean;
  footprint: boolean;
  padNumbers: boolean;
  /// Net names: one per net over its pads, and on each via.
  netNames: boolean;
  /// The pin-1 dot beside each footprint (a Setup preference).
  pin1Marks: boolean;
};

const STORAGE_KEY = 'air-eda:pcb:part-text';
const DEFAULTS: PartTextVisibility = { refdes: true, footprint: false, padNumbers: true, netNames: true, pin1Marks: true };

function load(raw: string | null): PartTextVisibility {
  try {
    const stored = JSON.parse(raw ?? '{}') as Partial<PartTextVisibility>;
    return {
      refdes: stored.refdes !== false,
      footprint: stored.footprint === true,
      padNumbers: stored.padNumbers !== false,
      netNames: stored.netNames !== false,
      pin1Marks: stored.pin1Marks !== false,
    };
  } catch {
    return DEFAULTS;
  }
}

/// A viewer preference, the same on every board, so it is kept per browser
/// rather than per project.
const usePreference = displayPreference(STORAGE_KEY, load);
export function usePartTextVisibility() {
  const [visibility, setVisibility] = usePreference();
  const toggle = (key: keyof PartTextVisibility) =>
    setVisibility((previous) => ({ ...previous, [key]: !previous[key] }));
  return { partText: visibility, togglePartText: toggle };
}
