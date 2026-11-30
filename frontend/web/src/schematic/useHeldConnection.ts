/// The semantic identity of a non-pin wire origin.
///
/// The geometric run itself lives in `useWireRun` for every endpoint type.
/// This hook only keeps the extra information a terminal or label needs before
/// that shared run commits. Three things can be in hand:
///
/// - **a hierarchy endpoint** — a module terminal or child-instance port; the
///   run will draw from its resolved sheet point
/// - **a free-standing net label** — the run will attach its point to the
///   geometry it closes on
/// - **a pin-bound label being re-pointed** — no line is drawn; the run moves
///   the name from one pin to another
///
/// and a run can close on a pin, on a terminal, on a label, or in open sheet.
///
/// **Picking something up has to survive being pressed twice.** Nothing is
/// drawn between the press and the first mouse move — the rubber band needs
/// somewhere to run to — so an operator who presses, sees no line and presses
/// again looked like they were fighting a dead tool. Re-pressing the thing
/// already in hand is a no-op; Escape is the cancel, which is what the tool's
/// own hint says.

import { useState } from 'react';
import type { SchematicPoint } from './types';

export type HeldPort = {
  /// Unique solver endpoint key: `module:<port>` or `instance:<instance>:<port>`.
  portId: string;
  name: string;
  x: number;
  y: number;
  /// Only an unplaced module terminal needs a placement record before a line
  /// can reach it. Instance ports already live on their block's resolved edge.
  terminalId?: string;
};
export type HeldNetLabel = { key: string; net: string; x: number; y: number };
/// A label already naming a pin's net, picked up to be pointed at another pin.
export type HeldPinLabel = { key: string; pin: string; netName: string };

type Params = {
  canEditCircuit: boolean;
  /// The pin a run started from, when it started from one — the canvas's own
  /// state, read here so a run that began at a pin can close on a terminal or a
  /// label.
  wireStartPin: string | null;
  /// Put the canvas's own run state back to idle.
  resetWireRun: () => void;
  /// Current resolved point of a component pin. Free labels and hierarchy
  /// endpoints have their own points; a component pin is the one endpoint the
  /// held state must ask its owner to resolve.
  pinPoint: (pin: string) => SchematicPoint | null;
  ensureTerminalPlaced: (portId: string, x: number, y: number) => Promise<void>;
  clearLabelPlacement: (key: string) => Promise<void>;
  onBeginLayoutChange: () => void;
  reconnectLabel: (fromPin: string, toPin: string, netName: string) => Promise<boolean>;
  /// Begin or close the one shared geometric run. `closeWireAt` records the
  /// exact polyline, including all corners the operator has already placed.
  beginWireAt: (point: SchematicPoint) => void;
  closeWireAt: (point: SchematicPoint) => boolean;
  finishWireRun: (point: SchematicPoint) => void;
};

export function useHeldConnection(params: Params) {
  const [heldPort, setHeldPort] = useState<HeldPort | null>(null);
  const [heldNetLabel, setHeldNetLabel] = useState<HeldNetLabel | null>(null);
  const [heldPinLabel, setHeldPinLabel] = useState<HeldPinLabel | null>(null);

  function clear() {
    setHeldPort(null);
    setHeldNetLabel(null);
    setHeldPinLabel(null);
  }

  function ensurePortPlaced(port: HeldPort): Promise<void> {
    return port.terminalId
      ? params.ensureTerminalPlaced(port.terminalId, port.x, port.y)
      : Promise.resolve();
  }

  /// The run closed on a pin. Returns whether anything was in hand to close —
  /// `false` leaves the press to the canvas's own pin-to-pin handling.
  function closeOnPin(pin: string): boolean {
    if (heldPort) {
      const held = heldPort;
      const target = params.pinPoint(pin);
      if (target) {
        void ensurePortPlaced(held)
          .then(() => {
            if (params.closeWireAt(target)) {
              clear();
            }
          });
      }
      return true;
    }

    if (heldNetLabel) {
      const target = params.pinPoint(pin);
      if (target) {
        if (params.closeWireAt(target)) {
          clear();
        }
      }
      return true;
    }

    if (!heldPinLabel) {
      return false;
    }

    const held = heldPinLabel;
    // Dropped back on the pin it came from: the label goes back to where the
    // sheet draws it, which is the only thing that changed.
    if (pin === held.pin) {
      params.onBeginLayoutChange();
      void params.clearLabelPlacement(held.key);
      clear();
      params.resetWireRun();
      return true;
    }

    void params.reconnectLabel(held.pin, pin, held.netName).then((success) => {
      if (!success) {
        return;
      }
      void params.clearLabelPlacement(held.key);
      clear();
      params.resetWireRun();
    });
    return true;
  }

  /// A press on a hierarchy endpoint: closes a run that was already going, or
  /// starts one from here.
  function pressPort(port: HeldPort) {
    if (!params.canEditCircuit) {
      return;
    }

    // Started from a pin: this endpoint is the far end, so close it here.
    if (params.wireStartPin) {
      void ensurePortPlaced(port).then(() => {
        if (params.closeWireAt({ x: port.x, y: port.y })) {
          clear();
        }
      });
      return;
    }

    // Started from a free-standing label: the endpoint joins the net that
    // label names, which is what the operator drew the line between.
    if (heldNetLabel) {
      void ensurePortPlaced(port)
        .then(() => {
          if (params.closeWireAt({ x: port.x, y: port.y })) {
            clear();
          }
        });
      return;
    }

    if (heldPort) {
      if (heldPort.portId === port.portId) {
        return;
      }
      const source = heldPort;
      void Promise.all([ensurePortPlaced(source), ensurePortPlaced(port)]).then(() => {
        if (params.closeWireAt({ x: port.x, y: port.y })) {
          clear();
        }
      });
      return;
    }
    setHeldPort(port);
    params.beginWireAt({ x: port.x, y: port.y });
  }

  /// A press on a free-standing net label. What the connection means depends on
  /// the other end: a pin joins the net the label names, and a hierarchy
  /// endpoint becomes another endpoint of it. Either way the label keeps
  /// naming the net — that is what a label is for.
  function pressNetLabel(label: { key: string; net: string; x: number; y: number }) {
    if (!params.canEditCircuit) {
      return;
    }

    if (params.wireStartPin) {
      if (params.closeWireAt({ x: label.x, y: label.y })) {
        clear();
      }
      return;
    }

    if (heldPort) {
      const held = heldPort;
      void ensurePortPlaced(held)
        .then(() => {
          if (params.closeWireAt({ x: label.x, y: label.y })) {
            clear();
          }
        });
      return;
    }

    if (heldNetLabel?.key === label.key) {
      return;
    }
    setHeldNetLabel({ key: label.key, net: label.net, x: label.x, y: label.y });
    params.beginWireAt({ x: label.x, y: label.y });
  }

  function takePinLabel(held: HeldPinLabel) {
    setHeldPinLabel(held);
  }

  /// The run was ended in open sheet. Returns whether anything was in hand —
  /// `false` leaves the gesture to the canvas's own pin-run handling.
  function finishInOpenSheet(end: SchematicPoint): boolean {
    if (!heldNetLabel && !heldPort) {
      // A label being re-pointed has no line to draw; put it down rather than
      // leave it stuck to the cursor.
      if (!heldPinLabel) {
        return false;
      }
      setHeldPinLabel(null);
      params.resetWireRun();
      return true;
    }

    params.finishWireRun(end);
    clear();
    params.resetWireRun();
    return true;
  }

  /// Escape, or a tool change: whatever is in hand goes back down, and nothing
  /// is recorded.
  function abandon() {
    clear();
  }

  return {
    heldPort,
    heldNetLabel,
    heldPinLabel,
    closeOnPin,
    pressPort,
    pressNetLabel,
    takePinLabel,
    finishInOpenSheet,
    abandon,
  };
}
