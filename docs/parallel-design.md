# 複数の AI Agent で基板を並列設計する

ローカルの開発版 API と MCP を同じ版で起動する。v0.1.49 LTS の配布版には未搭載。Agent 向けの手順は [air-eda-parallel-design](../mcp-server/skills/air-eda-parallel-design/SKILL.md) を参照。

## 別々の基板を担当する

1. 先に対象のプロジェクト ID を確認する。表示名は重複することがある。大きな変更の前に保存版を作る。
2. 同じローカル API に対し、Agent ごとに独立した stdio プロセスを使う。1 接続を共有する複数のチャットは同じ担当になる。
3. 各接続で `list_agent_sessions` を確認し、`bind_agent_project` に下記のような引数を渡す。別の基板なら scope は省略して基板単位で予約する。

```json
{"project_id":"board-a","agent_id":"alpha"}
```

```json
{"project_id":"board-b","agent_id":"beta"}
```

4. 返された ID と版を確認する。予約に失敗したら作業を止める。予約後は担当外のプロジェクトや共有ライブラリの変更はできない。設計ツールには毎回同じ project_id を指定する。長い自動配線は `auto_route` の `run_async: true` と `get_route_progress` を使う。
5. ローカルのダッシュボードで担当、最近の操作、探索枠を確認できる。全ジョブの終了後に `release_agent_project` に project_id を渡す。別の担当には再接続する。生存通知は 30 秒ごとで、異常終了後の予約は最終更新から 120 秒で失効する。API 再起動時は再接続して保存状態を確認する。

### 起動時に固定する場合

既存のデスクトップ用 MCP 設定を別名で複製し、command、args、接続先の環境変数を維持して、各 env に次の値を追加する。ID は実際の値に置き換える。各 Agent には自分の接続だけを割り当てる。

```toml
[mcp_servers.air-eda-A.env]
AIR_EDA_PROJECT_ID = "board-a"
AIR_EDA_AGENT_ID = "alpha"

[mcp_servers.air-eda-B.env]
AIR_EDA_PROJECT_ID = "board-b"
AIR_EDA_AGENT_ID = "beta"
```

この場合は起動時に予約される。次の分担範囲も指定する場合は同じ env に `AIR_EDA_AGENT_SCOPE = '{"nets":["BOOT_CONFIG1"]}'` のように JSON 文字列を追加する。

## 同じ基板の一部を分担する

全員が予約時に scope を指定する。保存済みのネット名のリスト nets または矩形 area を使う。両方指定すると両条件を満たす必要がある。担当同士のネットまたは矩形を重ならないように分ける。矩形は左、上、右、下の順で、1 mm が 10 単位、下向きが Y 正方向。配線幅やビア外径を含めて収める。

- 分担時に追加できるのは直線の `add_trace` と貫通ビアの `add_via`。既存配線の削除、円弧、部品移動や基板全体の自動配線は分担を終了してから行う。
- `get_edit_history` で版を読み、`preview_agent_changes` に project_id、base_revision（文字列）、operations を渡す。最新の基板で検査するため、rebased が真なら他の担当の変更も確認する。
- preview.safe_to_apply、regression_issue_count、影響ネットと新規指摘を確認する。安全な候補だけを `merge_agent_changes` に project_id と preview.candidate_id で渡す。自分の最新候補のみ有効。基板やフットプリントが変わり競合したら再取得・再検査してから判断する。
- 統合後に接続と銅箔を確認し、全担当の作業後に DRC、等長、参照面と製造条件をまとめて再検査する。

## 並列度と制限

プロジェクトごとに書き込みを調停する。探索は並列実行できるが、共有データの更新や SQLite への最終保存では待ち時間が生じる。担当予約は対応クライアント間の操作ミスを防ぐ機能で、OS のアクセス制御は提供しない。GUI や旧クライアントからの同時編集は避ける。

既定の探索枠は CPU 数の半分と、物理メモリの半分を 3,072 MiB で割った値の小さい方を 1〜4 に収める。メモリを取得できない場合は総量 12 GiB と仮定する。API 起動時の AIR_EDA_COMPUTE_MEMORY_MB で計算用の予算を、AIR_EDA_COMPUTE_SLOTS で枠数を直接指定できる（枠数 0 は無制限）。メモリ使用量に強制上限はない。満杯の場合は HTTP 503 / COMPUTE_BUSY が返るため、空き枠を待って再試行する。

## 再現試験

リポジトリ直下で API と MCP をビルドして実行する。専用の一時データ領域に ZIP を読み込む。ZIP 引数を両方省略すると同梱の RC 基板を使う。実基板 ZIP はリポジトリに含めない。試験用基板には外すと未接続になる表層直線と、分担可能な 2 ネットが必要。

```sh
cargo build --manifest-path backend/Cargo.toml --locked --release -p api-rs --bin api-rs
npm --prefix mcp-server run build
node mcp-server/scripts/check-parallel-design.mjs backend/target/release/api-rs board-a.air-eda.zip board-b.air-eda.zip
```

QRB2210 の 8 層基板 M8 と M9 EVT11B のコピーに別々のシルク文字を追加し、各 BOOT_CONFIG1 の直線 1 本を外した状態から A* を並列実行した。探索 2 枠の同時使用を観測し、両基板の未接続数は 0 → 1 → 0 となった。別の M8 コピーでは BOOT_CONFIG1 と USB0_HS_DP の復元を分担し、古い候補の拒否と再検査後の統合を確認した。復元後の全配線 4,092 本とビア 3,999 個が元データと一致した。試験対象は部分再配線と競合制御で、全配線の再生成や製造判定は含まない。
