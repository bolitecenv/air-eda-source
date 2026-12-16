import { useLabel } from '../common/labels';
import { apiError } from '../common/projectTransfer';
import { useErrorText } from '../common/language';
import { useRef, useEffect, useState } from "react";
import { useText } from "../common/language";
import type { SchematicWorkspaceProps } from "./workspaceTypes";
import "./smartLayout.css";

type Tile = {
  id: string;
  name: string;
  x: number;
  y: number;
  w: number;
  h: number;
};
type Diagram = {
  area: number;
  page?: { name: string; width_mm: number; height_mm: number };
  tiles: Tile[];
  overlaps: number;
  outside: number;
};
type Port = {
  id: string;
  port: string;
  links: { net: string; peers: string[] }[];
};
type Block = {
  id: string;
  name: string;
  refdes: string;
  groups: Record<string, Port[]>;
};
type RouteStats = {length:number;vertices:number;crossings:number};
type Sheet = {
  routing_before?:RouteStats;
  routing_after?:RouteStats;
  id: string;
  name: string;
  before: Diagram;
  after?: Diagram;
  skipped?: string;
  interfaces: Block[];
  issues_after: Record<string, number>;
  regressed: boolean;
};
type Result = {
  safe: boolean;
  preview_id: string;
  top: string;
  count: number;
  sheets: Sheet[];
};
type Props = Pick<
  SchematicWorkspaceProps,
  | "projectId"
  | "onFlushForSymbolUnits"
  | "onSymbolUnitsApplied"
  | "canEditLayout"
  | "activeModuleId"
> & { close: () => void };

function InterfaceMap({
  block,
  blocks,
  choose,
}: {
  block: Block;
  blocks: Block[];
  choose: (id: string) => void;
}) {
  const labelText = useLabel();
  const t = useText();
  const [rails, showRails] = useState(false);
  const [focus, setFocus] = useState("");
  // Group only ports whose endpoints really share a net with the selected block.
  const edges = blocks
    .filter((b) => b !== block)
    .map((b) => {
      const nets = new Map<string, string>();
      for (const [family, ports] of Object.entries(block.groups)) {
        if (!rails && ["Power", "Ground"].includes(family)) continue;
        for (const p of ports)
          for (const link of p.links)
            if (link.peers.includes(b.id)) nets.set(link.net, family);
      }
      const groups = new Map<string, number>();
      for (const family of nets.values())
        groups.set(family, 1 + (groups.get(family) ?? 0));
      return { b, nets, groups: [...groups].sort((a, b) => b[1] - a[1]) };
    })
    .filter((e) => e.nets.size)
    .sort((a, b) => b.nets.size - a.nets.size);
  const rows = Math.max(1, Math.ceil(edges.length / 2));
  const height = rows * 91 + 24;
  const chosen = edges.find((e) => e.b.id === focus) ?? edges[0];
  return (
    <div className="interface-map">
      <header>
        <strong>
          {block.refdes}　{block.name}
        </strong>
        <label>
          <input
            type="checkbox"
            checked={rails}
            onChange={(e) => showRails(e.target.checked)}
          />{" "}
          {t("電源・GND を含む", "Include power and ground")}
        </label>
      </header>
      {edges.length ? (
        <>
          <svg viewBox={`0 0 820 ${height}`} width="100%">
            <rect
              x="345"
              y="26"
              width="130"
              height={height - 52}
              rx="6"
              fill="#124b40"
            />
            <text
              x="410"
              y={height / 2 - 5}
              textAnchor="middle"
              fontSize="18"
              fontWeight="650"
              fill="white"
            >
              {block.refdes}
            </text>
            <text
              x="410"
              y={height / 2 + 16}
              textAnchor="middle"
              fontSize="12"
              fill="#cef1df"
            >
              {block.name.length > 16
                ? block.name.slice(0, 15) + "…"
                : block.name}
            </text>
            {edges.map((e, k) => {
              const right = k % 2 === 1,
                x = right ? 618 : 8,
                y = 56 + 91 * Math.floor(k / 2);
              const family = e.groups[0][0];
              const color = family.startsWith("DDR")
                ? "#236d9e"
                : family === "Power"
                  ? "#a05b12"
                  : "#1a7663";
              const count = e.nets.size,
                on = e === chosen;
              const select = () => setFocus(e.b.id);
              return (
                <g
                  key={e.b.id}
                  tabIndex={0}
                  role="button"
                  aria-label={e.b.name}
                  style={{ cursor: "pointer" }}
                  onClick={select}
                  onKeyDown={(ev) => {
                    if (ev.key === "Enter" || ev.key === " ") {
                      ev.preventDefault();
                      select();
                    }
                  }}
                >
                  <line
                    x1={right ? 475 : 202}
                    x2={right ? 618 : 345}
                    y1={y}
                    y2={y}
                    stroke={color}
                    strokeWidth={Math.min(5, 1 + Math.log(count))}
                  />
                  <circle
                    cx={right ? 475 : 345}
                    cy={y}
                    r="4.2"
                    fill="white"
                    stroke={color}
                    strokeWidth="2"
                  />
                  <rect
                    x={x}
                    y={y - 32}
                    width="194"
                    height="64"
                    rx="5"
                    fill={on ? "#dff1e7" : "white"}
                    stroke={on ? "#12634c" : "#b5cbc3"}
                    strokeWidth={on ? 2 : 1}
                  />
                  <text
                    x={x + 12}
                    y={y - 9}
                    fontSize="12"
                    fontWeight="700"
                    fill={color}
                  >
                    {e.b.refdes}
                  </text>
                  <text x={x + 12} y={y + 13} fontSize="13" fill="#1b332e">
                    {e.b.name.length > 24
                      ? e.b.name.slice(0, 23) + "…"
                      : e.b.name}
                  </text>
                  <text
                    x={right ? 546 : 273}
                    y={y - 10}
                    textAnchor="middle"
                    fontSize="12"
                    fontWeight="600"
                    fill={color}
                  >
                    {e.groups.length === 1
                      ? family.slice(0, 19)
                      : e.groups[0][1] === 1
                        ? t("複数信号", "Mixed signals")
                        : e.groups.length === 2 && e.groups[1][1] > 1
                          ? (family + " · " + e.groups[1][0]).slice(0, 19)
                          : family.slice(0, 13) + " + " + (e.groups.length - 1)}
                  </text>
                  <text
                    x={right ? 546 : 273}
                    y={y + 19}
                    textAnchor="middle"
                    fontSize="11"
                    fill="#536e67"
                  >
                    {count} {count === 1 ? "net" : "nets"}
                  </text>
                  <title>{[...e.nets.keys()].join(", ")}</title>
                </g>
              );
            })}
          </svg>
          <details key={chosen.b.id}>
            <summary>
              {block.refdes} ↔ {chosen.b.refdes}　{chosen.b.name} ·{" "}
              {chosen.nets.size} {labelText('captionNets')}
            </summary>
            <div>
              <button onClick={() => choose(chosen.b.id)}>
                {t("このモジュールを中心に表示", "Center this module")}
              </button>
            </div>
            {[...chosen.nets].map(([net, family]) => (
              <div key={net}>
                {net} · {family}
              </div>
            ))}
          </details>
        </>
      ) : (
        <p>{t("対象の接続なし", "No matching connections")}</p>
      )}
    </div>
  );
}

function DiagramView({
  diagram,
  selected,
  choose,
  blocks,
}: {
  diagram: Diagram;
  selected: string;
  choose: (id: string) => void;
  blocks: Block[];
}) {
  const w = diagram.page
    ? (diagram.page.width_mm * 20) / 2.54
    : Math.max(500, ...diagram.tiles.map((t) => t.x + t.w));
  const h = diagram.page
    ? (diagram.page.height_mm * 20) / 2.54
    : Math.max(300, ...diagram.tiles.map((t) => t.y + t.h));
  const peers = new Set(
    Object.values(blocks.find((i) => i.id === selected)?.groups ?? {})
      .flat()
      .flatMap((p) => p.links.flatMap((l) => l.peers)),
  );
  return (
    <svg viewBox={`0 0 ${w} ${h}`} width="100%" className="smart-sheet-map">
      <rect width={w} height={h} fill="#fff" />
      {diagram.tiles.map((b) => {
        const block = blocks.find((i) => i.id === b.id);
        const current = block && selected === b.id;
        const linked = peers.has(b.id);
        return (
          <g
            key={b.id}
            onClick={() => block && choose(b.id)}
            style={{ cursor: block ? "pointer" : "default" }}
          >
            <rect
              x={b.x}
              y={b.y}
              width={b.w}
              height={b.h}
              fill={
                current
                  ? "#11664f"
                  : linked
                    ? "#c0dfd6"
                    : block
                      ? "#eaf3ef"
                      : "#d5dad9"
              }
              stroke={block ? "#2c725f" : "#7b8582"}
              strokeWidth={w / 630}
            />
            {block && (
              <text
                x={b.x + b.w / 2}
                y={b.y + b.h / 2}
                fill={current ? "white" : "#123a2f"}
                textAnchor="middle"
                dominantBaseline="central"
                fontSize={Math.min(w / 30, b.h * 0.7, b.w * 0.42)}
              >
                {block.refdes}
              </text>
            )}
            <title>{b.name}</title>
          </g>
        );
      })}
    </svg>
  );
}
export function SmartLayout(props: Props) {
  const t = useText();
  const ref = useRef<HTMLDialogElement>(null);
  const [report, setReport] = useState<Result>();
  const describeError = useErrorText();
  const [error, setError] = useState("");
  const [active, setActive] = useState(props.activeModuleId ?? "");
  const [selected, setSelected] = useState("");
  const [map, setMap] = useState(false);
  const [pending, setPending] = useState(false);
  const path = "/api/v1/projects/" + encodeURIComponent(props.projectId);
  const sheet =
    report?.sheets.find((s) => s.id === active) ??
    report?.sheets.find((s) => s.id === report.top);
  const block =
    sheet?.interfaces.find((b) => b.id === selected) ?? sheet?.interfaces[0];
  async function request(expected?: string): Promise<Result> {
    const res = await fetch(path + "/schematic/smart-layout", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ apply: !!expected, expected_preview: expected }),
    });
    if (!res.ok) throw await apiError(res);
    return res.json();
  }
  useEffect(() => {
    const node = ref.current!;
    node.showModal();
    let live = true;
    void props
      .onFlushForSymbolUnits()
      .then(async () => (live ? request() : undefined))
      .then((r) => {
        if (live && r) setReport(r);
      })
      .catch((e) => {
        if (live) setError(e instanceof Error ? e.message : String(e));
      });
    return () => {
      live = false;
      node.close();
    };
  }, []);
  async function apply() {
    if (!report?.safe || pending) return;
    setPending(true);
    try {
      await request(report.preview_id);
      const res = await fetch(path);
      if (!res.ok)
        throw Error(
          t(
            "保存済み。再読み込みしてください。",
            "Saved. Reload to see changes.",
          ),
        );
      await props.onSymbolUnitsApplied(await res.json());
      props.close();
      requestAnimationFrame(() =>
        window.dispatchEvent(
          new CustomEvent("air-desktop:zoom", { detail: "fit" }),
        ),
      );
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setPending(false);
    }
  }
  return (
    <dialog
      ref={ref}
      className="smart-layout"
      aria-label={t("回路図を整理", "Organize schematic")}
      onCancel={(e) => {
        e.preventDefault();
        if (!pending) props.close();
      }}
      onKeyDown={(e) => e.stopPropagation()}
    >
      <header>
        <strong>{t("回路図を整理", "Organize schematic")}</strong>
        {report && (
          <select
            aria-label={t("シート", "Sheet")}
            value={sheet?.id}
            onChange={(e) => {
              setSelected("");
              setActive(e.target.value);
            }}
          >
            {[...report.sheets]
              .sort(
                (a, b) =>
                  Number(b.id === report.top) - Number(a.id === report.top) ||
                  a.name.localeCompare(b.name),
              )
              .map((s) => (
                <option key={s.id} value={s.id}>
                  {s.regressed ? "⚠ " : ""}
                  {s.name} · {s.before.page?.name} →{" "}
                  {s.after?.page?.name ?? "—"}
                </option>
              ))}
          </select>
        )}
        <button
          disabled={pending}
          onClick={props.close}
          aria-label={t("閉じる", "Close")}
        >
          ×
        </button>
      </header>
      {error ? (
        <p role="alert">{describeError(error)}</p>
      ) : !sheet ? (
        <p>{t("配置と接続を検査中…", "Checking layout and connectivity…")}</p>
      ) : (
        <main>
          <div className="smart-plan">
            {block && (
              <div className="smart-tabs">
                <button aria-pressed={!map} onClick={() => setMap(false)}>
                  {t("配置比較", "Compare")}
                </button>
                <button aria-pressed={map} onClick={() => setMap(true)}>
                  {t("接続図", "Interfaces")}
                </button>
              </div>
            )}
            {map && block ? (
              <InterfaceMap
                key={block.id}
                block={block}
                blocks={sheet.interfaces}
                choose={setSelected}
              />
            ) : (
              <>
                {sheet.skipped ? (
                  <p>
                    {t("配置を維持", "Preserving layout")} · {sheet.skipped==="no safe wire improvement"?t('安全に短縮できる配線なし','No safe wire improvement'):sheet.skipped}
                  </p>
                ) : null}
                <div className="smart-compare">
                  {[sheet.before, sheet.after].map(
                    (d, i) =>
                      d && (
                        <section key={i}>
                          <h3>
                            {i ? t("整理後", "Proposed") : t("現在", "Current")}{" "}
                            <span>{d.page?.name}</span>
                          </h3>
                          <DiagramView
                            diagram={d}
                            blocks={sheet.interfaces}
                            selected={block?.id ?? ""}
                            choose={setSelected}
                          />
                          <small>
                            {t("重なり", "Overlaps")} {d.overlaps}　
                            {t("用紙外", "Outside")} {d.outside}
                          </small>
                        </section>
                      ),
                  )}
                </div>
                {sheet.routing_before && sheet.routing_after && (
                  <p>
                    {t('配線長（図面単位）','Wire length (sheet units)')} {sheet.routing_before.length} → {sheet.routing_after.length}　
                    {t('頂点','Vertices')} {sheet.routing_before.vertices} → {sheet.routing_after.vertices}　
                    {t('交差','Crossings')} {sheet.routing_before.crossings} → {sheet.routing_after.crossings}
                  </p>
                )}
                {sheet.after && sheet.before.area > 0 && (
                  <p>
                    {t("部品とモジュールの面積", "Component and module area")}　
                    <b>
                      {Math.round(
                        100 * (sheet.after.area / sheet.before.area - 1),
                      )}
                      %
                    </b>
                  </p>
                )}
                {Object.entries(sheet.issues_after).map(([k, v]) => (
                  <p key={k}>
                    {k} × {v}
                  </p>
                ))}
              </>
            )}
            {block && (
              <div className="smart-blocks">
                {sheet.interfaces.map((i) => (
                  <button
                    key={i.id}
                    aria-pressed={i === block}
                    onClick={() => setSelected(i.id)}
                  >
                    <b>{i.refdes}</b> {i.name}
                  </button>
                ))}
              </div>
            )}
          </div>
          {block && (
            <aside key={block.id}>
              <h3>
                {block.refdes}　{block.name}
              </h3>
              {Object.entries(block.groups)
                .sort((a, b) => b[1].length - a[1].length)
                .map(([k, ports]) => (
                  <details key={k}>
                    <summary>
                      {k} <b>{ports.length}</b>
                    </summary>
                    {ports.map((p) => (
                      <div key={p.id}>
                        <strong>{p.port}</strong>
                        {p.links.map((l) => (
                          <small key={l.net}>
                            {l.net === p.port ? "" : l.net + " · "}
                            {l.peers
                              .map(
                                (id) =>
                                  sheet.interfaces.find((b) => b.id === id)
                                    ?.refdes ?? id,
                              )
                              .join(" · ") || "—"}
                          </small>
                        ))}
                      </div>
                    ))}
                  </details>
                ))}
            </aside>
          )}
        </main>
      )}
      <footer>
        <span>
          {report &&
            (report.safe
              ? t("接続・PCB 一致", "Connectivity and PCB match")
              : t(
                  "検査不合格または対象なし",
                  "Check failed or no eligible sheets",
                ))}
        </span>
        <button disabled={pending} onClick={props.close}>
          {t("閉じる", "Close")}
        </button>
        <button
          className="smart-apply"
          disabled={!report?.safe || !!error || pending || !props.canEditLayout}
          onClick={apply}
        >
          {pending
            ? t("適用中…", "Saving…")
            : t(
                `${report?.count ?? 0} シートに適用`,
                `Apply to ${report?.count ?? 0} sheets`,
              )}
        </button>
      </footer>
    </dialog>
  );
}
