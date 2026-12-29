# FastHub 與 FastSetup 交接

**接力棒：** 進行中：Codex（2026-12-29 08:01 UTC+8）。[Issue #13](https://github.com/cct08311github/fast-hub/issues/13) 沿用 `codex/13-fasthub-portable`，主責與分支以 [AGENTS.md](../AGENTS.md) 為準。起點 `main` 的 `f01fb38` 已含 PR 9、10、11。

**不可發佈。** 2026-12-28 併入 `main` 的版本尚未完成全版審查。第一個正式版只出免安裝版，發佈前須另得使用者同意。FastSetup 擱置，**不可建立任何金鑰，包含測試金鑰**。

## 目前進度（2026-12-29）

- Codex 主責七個工具，Claude 只負責 fast-common。見[分工](suite.md#claude-與-codex-的分工)與[接力規則](relay.md)。FastHub 已有共用搜尋、剪貼簿、截圖、設定與系統匣。
- [截圖文字辨識](design.md#複製截圖文字)尚未啟用。免安裝版不含引擎與模型。框選後按 Ctrl+T 顯示提示，保留框選與剪貼簿。Enter 或 Ctrl+C 仍複製圖片。見 `tools/使用說明.txt`。
- `crates/app/src/ocr.rs` 只送出遮蓋後的選區。加入同版 `fast-ocr` 格式函式庫並重產授權檔。`clipboard_text` 驗證 `testcases/ocr.json` 的 61 筆案例。模擬測試涵蓋高縮放、失焦、逾時、取消、異常退出與剪貼簿保護。尚未實測讀字。
- [`d9e89a2` 檢查通過](https://github.com/cct08311github/fast-hub/actions/runs/52475086985)。Rust 測試 Linux 150 項、Windows 160 項，Python 各 20 項。Windows 免安裝版解壓與操作、供應鏈、授權檔比對及[公開檢查](https://github.com/cct08311github/fast-hub/actions/runs/52475086940)通過。只測三個 FastHub 套件，跳過 FastSetup，未上傳成品。`tools/test_release.py` 使用固定資料，不產生金鑰。
- 雙方尚未互看程式。全版審查須涵蓋 PR 9 後續修正、PR 10、11，以及前次漏審的 `crates/core/src/secret.rs`、`testcases/secret.json`、`docs/design.md` 密碼規則表。

## 下一步

1. 目標 Windows 電腦通過 FastProbe 最嚴格隔離後，才可用 `Picker::with_ocr` 接上獨立的 FastOcr。模型限 NTFS 或 ReFS，不退回一般隔離。實測遮蓋、讀字、取消、逾時、鎖定、程序退出與剪貼簿保護。
2. fast-common 仍固定 `3778f46`。待定案 SHA 更新 `crates/app`（含 `fast-ocr`）、`crates/core`、`crates/setup` 的 `Cargo.toml` 及 `Cargo.lock`。重跑 `python3 tools/licences.py` 與 `python3 tools/licences.py --check`，再驗證 Linux、Windows。
3. 依下方順序處理 PR 限制。凍結提交後執行全版 ai-review（含安全），修正後重驗與複審。使用者確認圖示清單、最終提交有全版收據、必要檢查通過且獲授權後才可合併。

## 未解決與待確認

- PR（含草稿）與 `main` 檢查會建立測試金鑰，禁止觸發。先另獲授權，確保流程調整本身及往後的 PR、主線推送均不建立金鑰。再 `git fetch origin`、同步主線、移除臨時分支設定，核對 `git diff origin/main -- .github/workflows/check.yml` 並重驗。無差異不代表可開 PR。
- 不直接改 fast-common。需求寫在本節，由 Claude 處理。可評估共用授權工具。
- 發佈前實測 Windows 遠端桌面全螢幕按 Ctrl+Alt+Break，再按 Ctrl+Alt+空白鍵開啟本機搜尋。含無 Break 鍵、視窗模式與按鍵轉送。說明不符須修正並複驗。
- Windows 待測截圖殘影、中文輸入法、跨權限貼上、鎖定通知重試、遠端中斷、登出、長按 Enter、登入啟動與更新中斷。Wine 不能代替實機。
- FastSetup 恢復後才處理既有 `actionlint` 警告 `SC2155` 與 `make_release.py` 不加 `--test` 的驗證，金鑰須另獲授權。
- 發佈前確認版本號及說明範例，重算壓縮檔指紋。長期保存同次建置的符號檔，位置待定，不公開上傳。

[保險箱決議](suite.md#密碼保險箱)仍有效。其餘定案、完整待測清單、舊審查與已試做法見[接手前紀錄](https://github.com/cct08311github/fast-hub/blob/f01fb38bbf9dbd24cfdebcabae025dc9556820b3/docs/HANDOFF.md)。
