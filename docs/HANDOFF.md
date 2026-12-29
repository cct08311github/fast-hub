# FastHub 與 FastSetup 交接

**接力棒：** 進行中：Codex（2026-12-29 08:01 UTC+8）。[Issue #13](https://github.com/cct08311github/fast-hub/issues/13) 的工作分支為 `codex/13-fasthub-portable`，從 `main` 的 `f01fb38` 開出，已包含 PR 9、10、11。

**不可發佈。** 2026-12-28 併入 `main` 的版本尚未完成全版審查。第一個正式版只出免安裝版，發佈前須另得使用者同意。FastSetup 擱置，**不可建立任何金鑰，包含測試金鑰**。

## 目前進度（2026-12-29）

- Codex 主責七個工具，Claude 只負責 fast-common。見[分工](suite.md)與[接力規則](relay.md)。FastHub 已有共用搜尋、剪貼簿、截圖、設定與系統匣。
- [截圖文字辨識](design.md#複製截圖文字)尚未啟用。免安裝版不含引擎與模型。框選後按 Ctrl+T 顯示提示，保留框選與剪貼簿。Enter 或 Ctrl+C 仍複製圖片。見 `tools/使用說明.txt`。
- `crates/app/src/ocr.rs` 只送出遮蓋後的選區。已加入同版 `fast-ocr` 格式函式庫並重產授權檔。`clipboard_text` 驗證 `testcases/ocr.json` 的 47 筆案例。模擬測試涵蓋高縮放、失焦、逾時、長按 Esc、異常退出與剪貼簿保護。尚未實測讀字。
- [`4d70e12` 檢查通過](https://github.com/cct08311github/fast-hub/actions/runs/52472489732)。Rust 測試 Linux 150 項、Windows 160 項，Python 各 20 項。Windows 免安裝版解壓與操作、供應鏈、授權檔比對及[公開內容檢查](https://github.com/cct08311github/fast-hub/actions/runs/52472489716)通過。只測三個 FastHub 套件，跳過 FastSetup，未上傳成品。`tools/test_release.py` 使用固定測試資料，不產生金鑰。
- 雙方尚未互看程式。全版審查須涵蓋 PR 9 後續修正、PR 10、11，以及前次漏審的 `crates/core/src/secret.rs`、`testcases/secret.json`、`docs/design.md` 密碼規則表。

## 下一步

1. 目標 Windows 電腦通過 FastProbe 最嚴格隔離後，才可用 `Picker::with_ocr` 接上獨立的 FastOcr。模型限 NTFS 或 ReFS，不退回一般隔離。實測遮蓋、讀字、取消、逾時、鎖定、程序退出與剪貼簿保護。
2. fast-common 仍固定 `3778f46`。待定案 SHA 更新 `crates/app`（含 `fast-ocr`）、`crates/core`、`crates/setup` 的 `Cargo.toml` 及 `Cargo.lock`。重跑 `python3 tools/licences.py` 與 `python3 tools/licences.py --check`，再驗證 Linux、Windows。
3. 另案處理下方 PR 限制，移除臨時設定並通過必要檢查。凍結提交後用 ai-review 獨立審查全部程式碼（含安全），修正後重驗與複審。請使用者確認最終圖示清單。取得最終提交的全版收據並獲授權後才可合併。

## 未解決與待確認

- PR 與 `main` 原檢查會建立測試金鑰，目前不得觸發。開 PR 前須另獲授權安排無金鑰流程。合併前必須移除 Issue #13 的臨時分支設定，以 `git diff origin/main -- .github/workflows/check.yml` 核對並重新驗證。
- 不要直接改 fast-common。需求寫在本節，由 Claude 處理。日後可評估共用第三方授權工具。
- 發佈前須在 Windows 遠端桌面全螢幕下實測，按 Ctrl+Alt+Break 切回視窗，再按 Ctrl+Alt+空白鍵，確認本機 FastHub 顯示搜尋視窗。另測無 Break 鍵與轉送快速鍵的情況。
- Windows 待測截圖殘影、中文輸入法、跨權限貼上、鎖定通知重試、遠端中斷、長按 Enter 提示與登入啟動。Wine 截圖不能代表 Windows。
- FastSetup 恢復後才處理既有 `actionlint` 警告 `SC2155` 與 `make_release.py` 不加 `--test` 的驗證，金鑰須另獲授權。
- 發佈前確認版本號及說明範例，重算壓縮檔指紋。長期保存同次建置的符號檔，位置待定，不公開上傳。

設計決議、未驗證清單、舊版審查與已試做法見[接手前紀錄](https://github.com/cct08311github/fast-hub/blob/f01fb38bbf9dbd24cfdebcabae025dc9556820b3/docs/HANDOFF.md)。工作分支與後續順序以本頁為準。
