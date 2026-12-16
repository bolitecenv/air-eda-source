import type { LocalizedMessage } from '../common/language';
import { useEffect, useState } from 'react';
import { physicalComponentId } from './symbolUnits';
import type { SchematicNetLine, SchematicProjectDto } from './types';

type Params = {
  stateScopeKey: string;
  project: SchematicProjectDto | null;
  moduleInstanceIds: string[];
  schematicNetLines: SchematicNetLine[];
  setStatus: (status: LocalizedMessage) => void;
};

/// Selection key prefix for a module placed on the sheet, which is an instance
/// in the parent module rather than a component.
const MODULE_INSTANCE_PREFIX = 'module-instance:';

/** Keeps component, instance, pin and wire selections valid for the active sheet. */
export function useSchematicSelection({ stateScopeKey, project, moduleInstanceIds, schematicNetLines, setStatus }: Params) {
  const [selectedComponentId, setSelectedComponentId] = useState<string | null>(null);
  const [selectedComponentIds, setSelectedComponentIds] = useState<string[]>([]);
  const [selectedPins, setSelectedPins] = useState<string[]>([]);
  const [selectedNetLineKey, setSelectedNetLineKey] = useState<string | null>(null);
  useEffect(() => {
    setSelectedComponentId(null);
    setSelectedComponentIds([]);
    setSelectedPins([]);
    setSelectedNetLineKey(null);
  }, [stateScopeKey]);

  useEffect(() => {
    if (!project) {
      return;
    }
    const components = project?.schematic.components ?? [];

    if (selectedComponentId) {
      const exists = selectedComponentId.startsWith(MODULE_INSTANCE_PREFIX)
        ? moduleInstanceIds.includes(selectedComponentId.slice(MODULE_INSTANCE_PREFIX.length))
        : components.some((component, index) => {
            const instanceKey = `${component.id}#${index}`;
            return component.id === physicalComponentId(selectedComponentId) || instanceKey === selectedComponentId;
          });
      if (!exists) {
        setSelectedComponentId(null);
      }
    }

    setSelectedComponentIds((previous) =>
      previous.filter((id) =>
        id.startsWith(MODULE_INSTANCE_PREFIX)
          ? moduleInstanceIds.includes(id.slice(MODULE_INSTANCE_PREFIX.length))
          : components.some((component, index) => `${component.id}#${index}` === id || component.id === physicalComponentId(id)),
      ),
    );
  }, [project, selectedComponentId]);

  useEffect(() => {
    setSelectedNetLineKey((previous) => (
      previous && schematicNetLines.some((line) => line.key === previous)
        ? previous
        : null
    ));
  }, [schematicNetLines]);

  function togglePinSelection(pin: string) {
    setSelectedPins((previous) => {
      if (previous.includes(pin)) {
        const next = previous.filter((value) => value !== pin);
        setStatus({ ja: `ピン選択: ${next.length}件`, en: `Selected pins: ${next.length}` });
        return next;
      }

      if (previous.length >= 2) {
        const next = [previous[1], pin];
        setStatus({ ja: `ピン選択: ${next.join(' ↔ ')}`, en: `Selected pins: ${next.join(' ↔ ')}` });
        return next;
      }

      const next = [...previous, pin];
      setStatus({ ja: `ピン選択: ${next.length}件`, en: `Selected pins: ${next.length}` });
      return next;
    });
  }

  function clearSelectedPins() {
    setSelectedPins([]);
    setStatus({ ja: 'ピン選択をクリアしました', en: 'Pin selection cleared.' });
  }

  return {
    selectedComponentId, setSelectedComponentId, selectedComponentIds, setSelectedComponentIds,
    selectedPins, setSelectedPins, selectedNetLineKey, setSelectedNetLineKey, togglePinSelection,
    clearSelectedPins,
  };
}
