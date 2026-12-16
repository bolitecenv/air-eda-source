# AIR-eda GUI と MCP の機能差分

2026-12-16。公開版 v0.1.49 LTS の後の開発ソースを対象にした。PCB 文字 6 ツール、P0〜P2 の 18 ツール、並列設計と回路図整理の各 5 ツール、シート整理の 3 ツールは LTS 配布済みバイナリには含まれない。

[全ツール・操作モード・変更操作・HTTP ルートの一覧](gui-mcp-inventory.md)には stdio の公開ツール 231 件、エディター 3 種の操作モード 28 件、Rust の変更操作 68 種、設計・ローカルのパス 229 件を収録した。画面は frontend/web/src 以下、デスクトップは desktop、MCP の入力と実処理は mcp-server/src、保存の可否は backend/core-rs と backend/api-rs を照合した。画面上の操作目的でまとめ、同じ目的のショートカットやメニューは統合した。クラウド管理画面、外部サービス本体、個別の全ボタンの実機試験は対象外。

- **対応** は目的に対応する公開ツールがある。画面の全オプションが等しいことまでは示さない。
- **部分** は一部のみ、または別のワークフローで近い結果を得られる。
- **汎用** は `apply_changeset` に低水準の操作を渡す経路がある。生成・プレビュー・競合保護は個別に確認が必要。全件置換を通常の編集手段にしない。
- **不足** は GUI 相当の公開手段が見つからない。**画面** はローカルな表示・端末操作で、同等の自動操作は原則不要。

65 項目の内訳は対応 42、部分 16、汎用 2、不足 2、画面 3。

## プロジェクト・履歴・アプリ

| 操作 | 判定 | MCP と制約 |
|---|---|---|
| [複数 Agent の担当予約・一覧と配線案の統合](parallel-design.md) | 対応 | ローカル限定。bind_agent_project / list_agent_sessions / preview_agent_changes / merge_agent_changes / release_agent_project |
| 一覧、取得、作成、保存、読み込み | 対応 | list_projects / get_project / ensure_project / save_project / load_project |
| 名前、製番、版、段階、説明、タグ、作成者、組織、アーカイブと復元 | 対応 | get_project_info / update_project_info。印字に影響する変更をプレビュー可能 |
| サムネイル、現在の 3D 画像を採用 | 部分 | 設定済みかは取得可能。専用更新スキーマに画像がない |
| 複製・削除 | 部分 | 作業コピーとアーカイブ入出力あり。GUI の duplicate 指定や直接削除は未公開 |
| ZIP 入出力、既存 KiCad 取り込みの再読込 | 部分 | import_project_archive / download_project_archive。import/kicad/refresh の専用操作なし |
| プロジェクトフォルダ、Git 連携、リンク、同期 | 不足 | local/folders、folder/link、folder/sync の操作なし。端末のアクセス許可を維持する必要あり |
| 保存版の作成、一覧、比較、復元 | 対応 | list_project_versions / save_project_version / compare_project_version / restore_project_version |
| 作業コピーの作成、差分、反映 | 対応 | list_project_working_copies / create_project_working_copy / review_project_working_copy / apply_project_working_copy |
| 作業記録、停止、復旧 | 対応 | list_project_activity / stop_project_activity / preview_project_activity_restore / restore_project_activity など |
| 直前の編集を Undo / Redo | 対応 | get_edit_history で対象の変更 ID と版を確認してから undo_project_edit / redo_project_edit。別の編集が入ると拒否する |
| 選択、履歴追従、タブ、ウィンドウ | 部分 | get_selection は読取。選択の変更、追従、表示操作なし |
| 言語、WebGL、更新チャネル、インストール、認証 | 画面 | 端末の設定として保持。設計操作と分離 |
| フィードバック | 対応 | submit_feedback / list_feedback |

## 回路図

| 操作 | 判定 | MCP と制約 |
|---|---|---|
| シート取得・描画、階層と展開部品 | 対応 | get_schematic_sheet / render_schematic / get_hierarchy / get_expanded_components |
| 部品追加、削除、交換 | 対応 | add_component / remove_component / replace_part とモジュール版 |
| シートの分類・表示順・階層ERC | 対応 | get_sheet_navigation / suggest_sheet_folders / set_sheet_navigation / render_schematic。左固定は端末設定。 |
| [回路図の整理、接続図、配置比較](smart-schematic.md) | 対応 | compact_module / group_interface_ports / arrange_schematic_smart / check_schematic_quality / preview_schematic_layout |
| 選択、移動、回転、整列、自動配置 | 部分 | patch_module_layout / arrange_schematic / arrange_module_schematic。マウス選択やスナップの再現なし |
| 結線、ラベル、未接続マーク | 対応 | connect_net / connect_nets / set_net_style / set_no_connect / patch_module_layout |
| 折れ線、頂点移動、線削除 | 汎用 | add_schematic_wire / update_schematic_wire / remove_schematic_wire。GUI の端点候補検索、正規化、確定の専用経路なし |
| 自由文字・矩形注釈 | 対応 | list_sheet_annotations / edit_sheet_annotations。シート座標で追加、置換、削除。未接続の線やほかの注釈は保持 |
| 用紙、ラベル位置、ミラー | 対応 | patch_module_layout の page、labels、label_mirrors。全置換フィールドに注意 |
| 階層ラベル、ポート、モジュール、インスタンス | 対応 | create_module / add_module_port / instantiate_module / connect_module_endpoint など |
| 階層化、部品ユニット分割 | 対応 | preview_module_extraction / extract_module / preview_symbol_units / apply_symbol_units |
| ERC・設計確認 | 対応 | run_design_check / run_validation / validate_module |

## PCB 設計

| 操作 | 判定 | MCP と制約 |
|---|---|---|
| 基板・パッド取得、領域調査、表示、未配線 | 対応 | get_board / get_board_pads / inspect_board_region / render_board / get_board_connectivity |
| 回路図との同期、層数、ネット別設定 | 対応 | sync_board_from_schematic / set_board_layer_count / set_net_setting |
| 外形、円、角丸、プレビュー | 対応 | get_board_outline / preview_board_outline / apply_board_outline / set_board_outline |
| 配置、回転、移動、固定、整列、端寄せ | 対応 | place_part / move_parts / preview_part_move / set_part_lock / align_parts / snap_to_edge / place_near_pin |
| 自動配置、領域、禁止帯、グループ | 部分 | auto_place_parts / reflow_parts_into_outline / set_board_keepout / set_placement_group / get_pcb_territories。領域変更は set_board_territory 等の汎用操作 |
| 直線、図形線、ビア | 対応 | add_trace / add_via。削除は remove_trace / remove_via の変更操作 |
| 円弧・ベジェの手動描画と制御点 | 部分 | route_bezier で絶対制御点または正規化ハンドルからベジェを生成し、円弧列として保存。単独の円弧のスイープ角指定は汎用操作 |
| インタラクティブ配線、途中ビア、層変更 | 部分 | route_bezier は開始パッド、ビア、前の配線の続きに対応。途中ビアの設置と取消を繰り返す単線の対話ワークフローは未対応 |
| 接続維持ドラッグ、分岐、ビア、円弧 | 対応 | preview_connected_drag と apply_board_candidate。既存配線 ID から本体が移動案を生成。接続を保持できない形状は拒否される |
| バス引き回し・一括ビア | 対応 | preview_bus_route / preview_bus_vias と apply_board_candidate。保存された先端を次の入力に使う |
| 自動配線、BGA、短絡修正 | 対応 | auto_route / get_route_progress / cancel_autoroute / plan_bga_fanout / fix_shorts |
| 差動ペア定義、経路の試行と適用 | 対応 | set_diff_pair_constraint / preview_diff_pair_route / route_diff_pair / remove_diff_pair_constraint |
| 一括等長、曲線再構成、測定 | 部分 | match_lengths / preview_length_smoothing / inspect_length_tuning。差動ペア一括補正や GUI の全モードとの一致はない |
| クリック区間のミアンダ、曲線上の区間指定 | 対応 | tune_trace_span で直線・曲線上の区間、振幅、間隔、半径、目標を指定。自由ドラッグと Undo に対応 |
| ベタ作成、削除、孤島接続 | 対応 | add_pour / remove_pour / preview_pour_island_stitches / stitch_pour_vias |
| ベタ再充填、解除、パラメータ編集 | 対応 | fill_pours / unfill_pours / update_pour。ネイティブのベタが対象。既存の外形を保持した充填解除や個別の再充填が可能 |
| 銅箔のくびれ自動修正 | 対応 | preview_neck_repair と apply_board_candidate。新規扱いの警告を集計し、詳細モードでは全変更内容を取得できる。判定不可の候補を自動適用しない |
| 自由文字の列挙、配置、編集、削除、空き領域 | 対応 | 今回の 6 ツール。下記参照 |
| 部品番号、部品テキストの表示 | 部分 | move_refdes / auto_place_silkscreen。所有者付きフィールドは自由文字ツールでは読取のみ |
| ロゴ・画像の取込、配置、移動、削除 | 対応 | preview_board_artwork / find_artwork_space / import_board_artwork / update_board_artwork / remove_board_artwork / check_board_artwork |
| マスク開口とシルク規則 | 汎用 | set_board_mask_graphics / set_part_soldermask_expansion / set_board_silkscreen_policy など |
| レイヤー強調、選択フィルター、表示色、パン、カーソル | 画面 | render_board は別途画像を生成。現在の GUI 表示設定は操作しない |
| 3D、筐体干渉、STEP | 部分 | export_board_3d / preview_mechanical_constraints / preview_footprint_model。カメラや画面キャプチャは未公開 |

## 製造・調達・ライブラリ・解析

| 操作 | 判定 | MCP と制約 |
|---|---|---|
| DRC、DFM、PCBA、整合性、提出可否 | 対応 | run_board_design_check / run_board_integrity_check / compare_jlcdfm / run_pcba_check / get_manufacturing_status |
| 製造プリセット、設計規則、HDI、パッド内ビア | 対応 | list_fabrication_profiles / get_via_in_pad_processes / apply_design_rules_preset / update_design_rules_config |
| Gerber、穴、実装座標、BOM、ネットリスト | 対応 | export_gerber / export_placement / export_assembly / export_bom / export_netlist。書き出し先は実行環境依存 |
| 製造プレビュー、鮮度確認、JLCPCB 提出物 | 部分 | export_jlcpcb_package / export_jlcpcb_bom / check_export_freshness。GUI の層別プレビュー操作は対象外 |
| 部品候補、調達先、代替比較、向き | 対応 | search_sourcing_candidates / get_project_sourcing / set_project_sourcing / compare_parts / resolve_jlcpcb_orientations |
| 部品検索、フットプリント形状、不足部品 | 対応 | search_library / get_library_part / search_footprints / get_footprint_geometry / list_missing_footprints |
| ライブラリへの新規登録・出典 | 部分 | add_library_part / add_footprint / record_part_evidence / set_component_provenance。共有登録は権限と公開範囲に注意 |
| シンボル・フットプリントのピン、パッド、線、矩形、円、多角形、移動、削除 | 対応 | list_editor_libraries / get_editor_library / edit_library_items。保存はライブラリ全体に影響し、基板の Undo とは別。版照合と明示確認が必要 |
| 3D モデルのプレビュー、登録、解除 | 部分 | list_footprint_models / preview_footprint_model / contribute_footprint_model / remove_footprint_model。ローカル公式モデルの一括取得は別 |
| KiCad ライブラリ、カタログとモデルパック導入 | 不足 | local-library 配下の端末インストール・ライセンス操作は未公開 |
| SPICE 条件、実行、結果 | 部分 | get_circuit_simulation / set_circuit_simulation / run_circuit_simulation。波形カーソルやキャンバス上の表示操作なし |
| 電源経路、DC 解析 | 対応 | set_power_path / get_power_paths / set_dc_analysis_conditions / analyze_dc_distribution |
| 熱・電磁界等の解析、取消、結果表示 | 対応 | list_analysis_extensions / set_analysis_conditions / run_analysis / cancel_analysis / get_analysis_result / show_analysis_result / hide_analysis_result。利用可能な拡張に依存 |
| 解析 PC 接続・ペアリング | 部分 | get_analysis_pc_app / get_analysis_pc_status。端末側の承認・解除操作は別 |
| 結果プローブ、グラフ上の対話操作 | 画面 | get_analysis_view と数値結果の取得は可能 |
| Agent 向け手順の取得 | 対応 | list_skills / read_skill と skill:// リソース。GUI 操作を必要としない |

## PCB 自由文字の使い方

1. `list_board_texts` で編集対象と revision を取得。既定は編集可能な文字のみ。include_readonly で参照専用の部品フィールド等も確認できる。部品座標と基板座標は coordinates で判別する。
2. `find_board_text_space` に project_id、text、layer、height、thickness を渡す。裏面の例は `{"text":"Rev.${REVISION}","layer":"back_silkscreen","height":10,"thickness":1.5}`。表裏のシルクのみ対象。候補点を有限個試す保守的な矩形検索なので、見つからなくても配置不能とは限らない。
3. `preview_board_text` に同じ条件と item.x、item.y を渡す。既存文字の移動は id と新しい座標を渡す。上から見た基板座標で 10 単位が 1 mm、時計回りが正。原点は回転前の文字左上で、インクの矩形中心とは異なる。裏面の既定は鏡像。item.shown_text で変数展開結果、include_strokes で実際の形状を取得できる。
4. `add_board_text` または `update_board_text` に同じ指定と expected_revision を渡す。削除は `remove_board_text` に id と expected_revision を渡す。版は文字列のまま扱う。競合したら再取得する。各書き込みは履歴 1 件。
5. シルクでは線幅・端・マスク・穴の違反を拒否する。possible_overlaps は既存インクの外接矩形との交差数で、誤検出を目視確認した場合だけ allow_overlap を指定する。DRC 違反は解除できない。Fab とユーザー層はシルク検査対象外。部品との実装後の視認性も含め、最終 DRC と製造プレビューを確認する。

## P0〜P2 の適用手順

[Agent 向け Skill](../mcp-server/skills/air-eda-editor-operations/SKILL.md) と [入力定義](../mcp-server/src/editorTools.ts) を参照。

| 処理 | プレビューと確定 |
|---|---|
| ベタ 3 操作、ベジェ、区間等長、回路図注釈 | 初回は commit_token を省略。結果を確認し、同じ入力で review_token を commit_token に指定。変更後は旧トークンを再利用しない |
| バス、ビア、ドラッグ、くびれ | 候補の変更内容、差分と対象ネットを確認。承認できる候補だけ preview.candidate_id を apply_board_candidate に渡す。バスとドラッグの軽量検査は全体 DRC を兼ねない |
| Undo / Redo | 直前に get_edit_history を読み、対象方向の available、作業者、変更理由を確認。expected_revision は文字列のまま、expected_changeset_id は対象の先頭 ID |
| ライブラリ | base_revision はプロジェクトとは独立した数値。保存には commit_token と confirm_library_write=true が必要。編集後は再取得する |
| 自動配線停止 | cancel_autoroute は実行中の対象に直接停止を要求する。停止を確認するには get_route_progress を読む |

座標は PCB では 10 単位で 1 mm。tune_trace_span の start と end は基板座標、target_mm と tolerance_mm は mm。回路図はシート座標。ライブラリではシンボルは mm、フットプリントは 10 単位で 1 mm。

## 実機能検証と残課題

隔離したローカル API に MCP の stdio クライアントを接続した。M8 の修正前コピーでは、候補適用後の再検査でくびれが 8 件から 0 件になった。移動などに伴う工程警告と参考通知 27 件が新規扱いで safe_to_apply は false。差分を確認した検証用コピーに限定して適用し、Undo で元の版に戻した。製造条件の承認や警告解消は行っていない。

M9 由来の部品と単純化した配線を使った試験基板では、ベタ操作、ベジェ確定、直線・曲線の区間等長、接続維持ドラッグ、2 本のバスとビア 2 個、注釈と履歴を試験した。試験用ライブラリでシンボルとフットプリントの移動・図形追加を確認した。全ての実基板で同じ結果を保証するものではない。

専用手段が不足する 2 項目はプロジェクトフォルダ連携とローカルライブラリ導入。単線配線の途中ビア操作、差動ペア一括等長、プロジェクト複製や画像設定などは部分対応。端末の権限と共有範囲を確認した上で拡張する。

## 再確認の観点

- [PCB GUI](../frontend/web/src/pcb/usePcbTextTool.ts)・[文字 API](../backend/api-rs/src/board_text/commands.rs)・[MCP 登録](../mcp-server/src/index.ts)・[Skill](../mcp-server/skills/air-eda-pcb-text/SKILL.md) の 4 箇所で入力、単位、保存結果を照合する。
- [回路図](../frontend/web/src/schematic/schematicInteractionHelpers.ts)、[ライブラリ](../frontend/web/src/library/libraryEditorConfig.ts)、[PCB](../frontend/web/src/pcb/types.ts) のツール追加時は機械抽出結果を再生成する。手動の比較表も見直す。名前の一致だけでは画面との同等性は判断できない。
- `node scripts/audit-gui.mjs --check` は mcp-server でビルド後に実行する。公開名や定義の増減を検出できる。引数やローカル UI のみの変更は別途レビューする。
