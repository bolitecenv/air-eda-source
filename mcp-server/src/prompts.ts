// Guided board-design prompts. Hosts such as claude.ai and Claude Desktop list
// MCP prompts as user-selectable entries but rarely read skill resources on
// their own, so each prompt carries the six-stage workflow inline and points at
// the full skill for hosts that can read it.

import type { McpServer } from "@modelcontextprotocol/server";
import { z } from "zod";

export const WORKFLOW_SKILL_URI = "skill://air-eda-board-workflow/SKILL.md";

/** The staged workflow in one paragraph, for the server instructions. */
export const WORKFLOW_SUMMARY = `Board work runs in six gated stages; read ${WORKFLOW_SKILL_URI} first:
(1) schematic — ERC clean; (2) board rules — manufacturer preset, layer count, net widths, differential-pair
and equal-length constraints; (3) placement (read skill://air-eda-pcb-placement/SKILL.md) — lock anchors and
keepouts, plan contiguous functional zones via get_pcb_territories, orient ICs by real pad edges, cluster
decoupling/crystal/series-R tightly around each IC with set_placement_group, and audit with
analyze_board_placement (BOARD_NET_UNROUTED is expected then); (4) BGA/fine-pitch fanout, dogbone or
user-accepted via-in-pad, before other routing; (5) routing critical-first — planes, differential pairs,
equal-length groups, then the rest; (6) DRC, DFM and the release gate. get_design_stage sorts every issue
into its stage and names current_stage, the earliest failing gate: start there; never fix an earlier stage's
problem in a later one. Save a project version at each passed gate.`;

const STAGES = `工程と、次へ進む条件（ゲート）:
1. 回路図 — run_design_check（各モジュール）と run_validation で ERC エラー0。警告には理由。全部品にフットプリント。
2. 基板ルール — 製造プリセット・層数・電源幅・差動ペア制約・等長グループを、配置の前に決める。
3. 部品配置 — skill://air-eda-pcb-placement/SKILL.md に従う。コネクタ・穴・Keepout を固定してロックし、get_pcb_territories でゾーンを分断なく設計、IC の向きを実パッド座標で揃え、パスコン・水晶・直列抵抗を各 IC 直近のクラスタにまとめて set_placement_group を設定。analyze_board_placement と配置系 DRC で合格を確認（未配線はこの時点では問題にしない）。
4. BGA ファンアウト — 他の配線より先に。plan_bga_fanout で案を作る（ピッチからドッグボーンか via in pad を選ぶ）。via in pad は費用が上がるので利用者の了承を記録する。
5. 配線 — プレーン → 差動ペア → 等長グループ → クロック等 → 電源パターン → 残りを auto_route。差動は接続と信号品質の2段階で合格判定、等長は端点まで接続済みが条件。
6. DRC・DFM・出荷判定 — run_board_design_check、run_board_integrity_check、compare_jlcdfm、export_gerber、get_manufacturing_status。`;

const COMMON = `進め方:
- 最初に ${WORKFLOW_SKILL_URI} と get_design_stage の guidance.skills を読んでください。Resources が使えない場合は list_skills と read_skill を使ってください。reconnect_required が true の場合は MCP を再接続してください。
- QRB2210・SMARC の設計では air-eda-qrb2210 を参照し、寸法や許容差には対象基板の仕様を使ってください。
- 各工程を begin_project_activity（例「工程3: 部品配置」）で始め、ゲートは get_design_stage で確かめ、通ったら save_project_version で版を残してください。
- 私は基板設計に詳しくないかもしれません。各ゲートで、何を確かめ、何が通り、何が残っていて、それが実物の基板にどう影響するかを、やさしい言葉で説明してください。必要なら render_schematic / render_board で図を見せてください。
- 層数や費用、via in pad・HDI の採用、固定した部品の移動、警告の見送りなど、私が決めることは、決める前に必ず聞いてください。
- auto_route が終わった、チェックが1つ通った、というだけで「製造できる」とは言わないでください。`;

function text(body: string) {
  return { messages: [{ role: "user" as const, content: { type: "text" as const, text: body } }] };
}

export function registerWorkflowPrompts(server: McpServer): void {
  server.registerPrompt(
    "design-new-board",
    {
      title: "新しい基板を設計する",
      description: "回路図から製造データまで、6つの工程とゲートに沿って新しい基板を設計します。",
      argsSchema: z.object({
        project_id: z.string().describe("作るプロジェクトの ID（英小文字・数字・ハイフン）"),
        goal: z.string().describe("どんな基板か（用途、主な部品やインターフェース、大きさ、製造先など、分かる範囲で）"),
      }),
    },
    ({ project_id, goal }) =>
      text(`AIR-eda でプロジェクト「${project_id}」の新しい基板を設計したいです。

作りたいもの:
${goal}

${STAGES}

${COMMON}
- 工程1を始める前に、設計を進めるのに欠かせないことだけを私に聞いてください（用途、主な部品、基板サイズや筐体の制約、コネクタと取り付け穴の位置、製造先、実装の要否）。プロジェクトやデータシートから分かることは聞かないでください。`),
  );

  server.registerPrompt(
    "continue-board-design",
    {
      title: "基板設計の続きをする",
      description: "今どの工程にいるかをチェック結果から判断し、そこから設計を続けます。",
      argsSchema: z.object({
        project_id: z.string().describe("続きをするプロジェクトの ID"),
      }),
    },
    ({ project_id }) =>
      text(`AIR-eda のプロジェクト「${project_id}」の設計の続きをお願いします。

${STAGES}

${COMMON}
- 推測で始めないでください。まず get_design_stage を呼び、current_stage（ゲートを通っていない最も早い工程）から再開してください。どの工程からか、その理由と、attention に挙がった工程を私に伝えてから始めてください。`),
  );

  server.registerPrompt(
    "review-board-readiness",
    {
      title: "製造に出せるか確認する",
      description: "設計を変えずに、全工程のゲートを確認して、製造に出せるかと残っている問題を報告します。",
      argsSchema: z.object({
        project_id: z.string().describe("確認するプロジェクトの ID"),
      }),
    },
    ({ project_id }) =>
      text(`AIR-eda のプロジェクト「${project_id}」が製造に出せる状態かを確認してください。設計は変更しないでください。

${STAGES}

確認の仕方:
- ${WORKFLOW_SKILL_URI} と skill://air-eda-release-gate/SKILL.md を読んでください。Resources が使えない場合は read_skill を使ってください。
- get_design_stage で全工程の判定を取り、工程1から順に報告してください。詳しく見る工程は stage を指定して呼び直してください。
- 結果は、工程ごとに「通過 / 未通過 / 未確認」と、その根拠（コードと件数）をまとめてください。未通過のものは、実物の基板にどう影響するかと、次にやることをやさしい言葉で書いてください。
- get_manufacturing_status の各段階も、unverified のものを含めてそのまま報告してください。`),
  );
}
