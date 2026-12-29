# FastHub 與 FastSetup 交接

**接力棒：** 進行中：Codex（2026-12-29 08:01 UTC+8）。[Issue #13](https://github.com/cct08311github/fast-hub/issues/13) 的工作分支為 `codex/13-fasthub-portable`，從 `main` 的 `f01fb38` 開出，已包含 PR 9、10、11。

**不可發佈。** 2026-12-28 併入 `main` 的版本尚未完成全版審查。第一個正式版只出免安裝版，發佈前須另得使用者同意。FastSetup 擱置，**不可建立任何金鑰，包含測試金鑰**。

## 目前進度（2026-12-29）

- Codex 主責七個工具，Claude 只負責 fast-common。見[分工](suite.md)與[接力規則](relay.md)。
- FastHub 已有搜尋、剪貼簿、截圖、設定、系統匣與錯誤日誌。[免安裝版](design.md#5b-免安裝版)的 `tools/使用說明.txt` 已補充遠端桌面快速鍵。
- [`730c8af` 檢查通過](https://github.com/cct08311github/fast-hub/actions/runs/52418106537)。Linux 通過 124 項 Rust 測試，Windows 通過 131 項（含解壓後操作 FastHub），另各通過 20 項 Python 測試。供應鏈、現有授權檔比對與[公開內容檢查](https://github.com/cct08311github/fast-hub/actions/runs/52418106488) 也通過。
- 分支 Rust 測試核對五個套件後只跑三個 FastHub 套件，不跑 FastSetup，不上傳成品。`tools/test_release.py` 用固定模擬簽章，不產生金鑰。
- 雙方尚未互看程式。全版審查須涵蓋 PR 9 後續修正、PR 10、11，以及前次漏審的 `crates/core/src/secret.rs`、`testcases/secret.json`、`docs/design.md` 密碼規則表。

## 下一步

1. **本項待補 SHA**。fast-common 的 Rust 相依版本仍為 `3778f46`。取得定案提交後，更新 `crates/app`、`crates/core`、`crates/setup` 的 `Cargo.toml` 和根目錄的 `Cargo.lock`，重跑 `python3 tools/licences.py` 與 `python3 tools/licences.py --check`，再驗證 Linux、Windows。
2. **另開對話做截圖文字辨識**。先確認 fast-common 的 FastOcr 可用。
3. **再開對話做全版審查與合併**。先處理下方 PR 流程限制，移除臨時設定並通過必要檢查，再凍結提交，用 ai-review 獨立審查全部程式碼（含安全）。修正後須重新檢查與複審，請使用者確認最終圖示清單。取得對應最終提交的全版收據並獲授權後才可合併。

## 未解決與待確認

- PR 與 `main` 原檢查會建立測試金鑰，目前不得觸發。開 PR 前須另獲授權安排無金鑰流程。合併前必須移除 Issue #13 的臨時分支設定，以 `git diff origin/main -- .github/workflows/check.yml` 核對並重新驗證。
- 不要直接改 fast-common。需求寫在本節，由 Claude 處理。日後可評估共用第三方授權工具。
- 發佈前須在 Windows 遠端桌面全螢幕下實測，按 Ctrl+Alt+Break 切回視窗，再按 Ctrl+Alt+空白鍵，確認本機 FastHub 顯示搜尋視窗。另測無 Break 鍵與轉送快速鍵的情況。
- Windows 待測截圖殘影、中文輸入法、跨權限貼上、鎖定通知重試、遠端中斷、長按 Enter 提示與登入啟動。Wine 截圖不能代表 Windows。
- FastSetup 恢復後才處理既有 `actionlint` 警告 `SC2155` 與 `make_release.py` 不加 `--test` 的驗證，金鑰須另獲授權。
- 發佈前確認版本號及說明範例，重算壓縮檔指紋。長期保存同次建置的符號檔，位置待定，不公開上傳。

既有設計決議、完整未驗證清單、舊版審查範圍與已試做法見 [主線接手前紀錄](https://github.com/cct08311github/fast-hub/blob/f01fb38bbf9dbd24cfdebcabae025dc9556820b3/docs/HANDOFF.md)。離線可用 `git show f01fb38:docs/HANDOFF.md` 查閱。工作分支與後續順序以本頁為準。
