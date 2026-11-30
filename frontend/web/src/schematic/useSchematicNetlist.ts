import { useEffect, useState } from 'react';
import { normalizeOpenedNetNames, type NetlistEntry } from './netlistModel';

export function useSchematicNetlist(projectId: string, showNetlistOverlay: boolean) {
  const [openedNetNames, setOpenedNetNames] = useState<string[]>([]);
  const [netlistEntries, setNetlistEntries] = useState<NetlistEntry[]>([]);

  // The netlist is the backend's answer (/export/netlist?format=json): the same
  // list the exported file contains, so the panel and the handoff always agree.
  useEffect(() => {
    if (!showNetlistOverlay) {
      return;
    }
    let cancelled = false;
    fetch(`/api/v1/projects/${projectId}/export/netlist?format=json`)
      .then((response) => (response.ok ? response.json() : Promise.reject(new Error(`HTTP ${response.status}`))))
      .then((data: Array<{
        name: string;
        pin_count: number;
        resolved_pins: Array<{
          token: string;
          component_id: string;
          refdes: string;
          value: string;
          pin_number: string;
          label: string;
        }>;
        connections: Array<{ from: string; to: string }>;
      }>) => {
        if (cancelled) {
          return;
        }
        setNetlistEntries(
          data.map((entry) => ({
            name: entry.name,
            pinCount: entry.pin_count,
            resolvedPins: entry.resolved_pins.map((pin) => ({
              token: pin.token,
              componentId: pin.component_id,
              refdes: pin.refdes,
              value: pin.value,
              pinNumber: pin.pin_number,
              label: pin.label,
            })),
            connections: entry.connections,
          })),
        );
      })
      .catch(() => {
        // Leave the previous list in place rather than flashing it empty.
      });
    return () => {
      cancelled = true;
    };
  }, [showNetlistOverlay, projectId]);

  useEffect(() => {
    if (!showNetlistOverlay) {
      return;
    }

    setOpenedNetNames((previous) => normalizeOpenedNetNames(netlistEntries, previous));
  }, [showNetlistOverlay, netlistEntries]);

  function toggleNetOpen(netName: string) {
    setOpenedNetNames((previous) =>
      previous.includes(netName) ? previous.filter((name) => name !== netName) : [...previous, netName],
    );
  }


  return { netlistEntries, openedNetNames, toggleNetOpen };
}
