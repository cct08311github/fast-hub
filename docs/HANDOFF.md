# FastHub 與 FastSetup 交接

**接力棒：** 進行中：Codex（2026-12-29 08:01 UTC+8）。[Issue #13](https://github.com/cct08311github/fast-hub/issues/13) 的工作分支為 `codex/13-fasthub-portable`，從 `main` 的 `f01fb38` 開出，已包含 PR 9、10、11。

**不可發佈。** 2026-12-28 併入 `main` 的版本尚未完成全版審查。第一個正式版只出免安裝版，發佈前須另得使用者同意。FastSetup 擱置，**不可建立任何金鑰，包含測試金鑰**。

## 目前進度（2026-12-29）

- Codex 主責 FastHub 等七個工具，Claude 只負責 fast-common。分工見 [suite.md](suite.md)，交接步驟見 [relay.md](relay.md)。
- FastHub 已有搜尋、剪貼簿、截圖、設定、系統匣與錯誤日誌。免安裝版旁沒有 FastSetup 時隱藏安裝與更新功能。打包與授權檔見 [design.md 第 5b 節](design.md#5b-免安裝版)。
- `tools/使用說明.txt` 已補充遠端桌面全螢幕時的快速鍵操作。實際遠端桌面環境仍待驗證。
- [`c6c5cf8` 檢查通過](https://github.com/cct08311github/fast-hub/actions/runs/52414023971)。Linux 通過 124 項 Rust 測試，Windows 通過 131 項（含解壓後操作 FastHub），另各通過 20 項 Python 測試。供應鏈、現有授權檔比對與[公開內容檢查](https://github.com/cct08311github/fast-hub/actions/runs/52414023918) 也通過。
- 本次只核准工作分支的推送檢查，Rust 測試限 FastHub 三個套件，不執行 FastSetup 安裝測試、不上傳成品。`tools/test_release.py` 使用固定模擬簽章，不產生金鑰。
- Claude 與 Codex 尚未互看程式。過去審查只覆蓋部分範圍，PR 9 後續修正與 PR 10、11 仍須納入全版審查。本次差異的審查不能取代全版收據。

## 下一步

1. **本項待補 SHA**。fast-common 的 Rust 相依版本仍為 `3778f46`。取得定案提交後，更新 `crates/app`、`crates/core`、`crates/setup` 的 `Cargo.toml` 和根目錄的 `Cargo.lock`，重跑 `python3 tools/licences.py` 與 `python3 tools/licences.py --check`，再驗證 Linux、Windows。
2. **另開對話做截圖文字辨識**。先確認 fast-common 的 FastOcr 可用。
3. **再開一個對話做全版審查與合併**。必要檢查全過、版本凍結後，用 ai-review 獨立審查全部程式碼（含安全）。逐項核實、修正並複審，請使用者確認最後版本的圖示清單。收據須對應實際提交，取得收據、通過必要檢查並獲合併授權後才可合併。

## 未解決與待確認

- **開 PR 前必須先處理**。依本次授權保留的 PR 與 `main` 檢查會產生測試金鑰，現在不可觸發。須先另獲授權，安排不建金鑰且符合必要檢查的合併與免安裝版建置流程。合併前移除 Issue #13 的臨時分支觸發條件。
- 共用元件需求只記在本節，交由 Claude 處理。不要直接改 fast-common。日後可評估共用 FastHub 與 FastEdit 的第三方授權工具。
- `actionlint` 在未變動的 FastSetup 腳本報出既有 `SC2155` 警告，恢復該工作前再處理。
- Windows 尚待實機驗證的項目含截圖殘影、中文輸入法、權限不同時貼上、鎖定與遠端中斷、重新登入後自動啟動。Wine 的隱藏視窗可能殘留在截圖裡，不能據此判定 Windows 的結果。
- 發佈流程待前述限制解除後再進行。確認版本號與說明範例，取同次建置的壓縮檔、指紋與符號檔，重算指紋。符號檔需長期保存，位置待定，不公開上傳。

既有設計決議、完整未驗證清單、舊版審查範圍與已試做法見 [主線接手前紀錄](https://github.com/cct08311github/fast-hub/blob/f01fb38bbf9dbd24cfdebcabae025dc9556820b3/docs/HANDOFF.md)。離線可用 `git show f01fb38:docs/HANDOFF.md` 查閱。工作分支與後續順序以本頁為準。
