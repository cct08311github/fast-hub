# FastHub 與 FastSetup 交接

**接力棒：** 進行中，Codex，2026-12-30 11:28（UTC+8），[#13 登記 8208654337](https://github.com/cct08311github/fast-hub/issues/13#issuecomment-8208654337)。從 `codex/13-fasthub-portable`（`0abd6a3`）接續首個免安裝正式版的驗收與審查。合併主線及發佈前另行確認。

**待審，未獲准合併或發佈。** 首版只出 [FastHub 免安裝版](design.md#5b-免安裝版)。FastSetup 擱置，不可建立任何金鑰，含測試金鑰。依 [AGENTS.md](../AGENTS.md) 的無金鑰清單測試，禁止全工作區測試、FastSetup 整合測試、`test-key` 與安裝演練。先查實際工作流程。現有 `main`（`f01fb38`）仍有舊檢查，不要在上面跑。

## 目前進度（2026-12-30）

- 候選版號以 `crates/app/Cargo.toml` 為準，暫定 1.0.0。FastSetup 仍是 0.1.0。壓縮檔名稱、包內核對指令與下載頁同步產生。
- FastVault 普通啟動，不加 `--request`。待確認實際支援版本後再調整。與已開啟工具的管道通訊不變。「鎖定全部」不啟動已關閉的工具。啟動規則見 [15 筆案例](../testcases/launch.json)。
- fast-common [定案版](https://github.com/cct08311github/fast-common/pull/1) `f60e38acaaefc259b5db16d2c0125065ba5cc706`。答案前有 4 位元組長度。FastPdf 1.8.2 起才傳要求，該版須採用相同格式。
- 上次 [Windows、Linux 與供應鏈檢查](https://github.com/cct08311github/fast-hub/actions/runs/52567941436)是 `b476327`。本次本機 Rust 156 項、Python 21 項通過，格式、Clippy、Windows 目標靜態檢查及授權檔比對通過。新版本的 Windows 操作、打包、供應鏈及審查進度見 [#13](https://github.com/cct08311github/fast-hub/issues/13)。
- [分工](suite.md#claude-與-codex-的分工)與[接力規則](relay.md)。fast-common 需求只記於此，交 Claude。可評估共用授權工具。

## 暫停修改

- 截圖文字辨識未啟用，不含引擎與模型。Ctrl+T 提示並保留選區與剪貼簿，Enter 或 Ctrl+C 複製圖片。已模擬遮蓋、取消、逾時與失焦等情況，未實測讀字。待目標 Windows 通過 FastProbe 最嚴格隔離後再評估 FastOcr 與 `Picker::with_ocr`。模型限 NTFS 或 ReFS，不退回一般隔離。
- 跨工具搜尋（`crates/core/src/search.rs`、`crates/app/src/win/tools.rs` 的詢問部分）等其他工具接上共用格式再繼續。兩項都保留程式，啟用前須獲准及審查，正式版全版審查仍包含。

## 合併與發佈前

1. 依規定先做獨立 Code Review、安全檢查、差異 ai-review。合併前重驗五項必要檢查。發佈前須全版 ai-review 含安全，以 `git ls-files` 逐檔核對（含 OCR、`text.rs`、`sign_on_mac.swift`、`4634fa7..e3696d9` 及 PR 9、10、11）。先合併再補審是一次性例外。僅 `crates/core/src/secret.rs`、`testcases/secret.json` 及 `docs/design.md` 密碼表的預檢命中行獲准本機補審。核對收據和圖片清單。最多三輪，低風險一次決定。
2. 遠端桌面全螢幕實測 Ctrl+Alt+Break 再按 Ctrl+Alt+空白鍵開本機搜尋，含無 Break 鍵、視窗模式與按鍵轉送。修正不符處，通過後移除使用說明的待確認註記才可發佈。
3. Windows 待測截圖殘影、中文輸入法、跨權限貼上、鎖定通知重試、遠端中斷、登出、長按 Enter、登入啟動與更新中斷。Wine 不能代替實機。
4. 合併後從同次檢查取 zip、指紋、下載頁文字與 `.pdb`，重算指紋並核對版本與說明。成品保留 90 天，符號檔須長期另存，不公開，位置待定。FastSetup 恢復時另驗 `make_release.py` 不加 `--test` 的流程，金鑰須另獲授權。

[保險箱決議](suite.md#密碼保險箱)仍有效。[前次交接與驗證細節](https://github.com/cct08311github/fast-hub/blob/0abd6a3c608f14076d4f41071ddfb0ad0cad7d47/docs/HANDOFF.md)
