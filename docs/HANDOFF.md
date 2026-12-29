# FastHub 與 FastSetup 交接

**接力棒：** 進行中：Codex（2026-12-29 21:14 UTC+8）。[Issue #13](https://github.com/cct08311github/fast-hub/issues/13) `codex/13-fasthub-portable`。

**`main`（`f01fb38`）含 PR 9、10、11。先合併再補審是一次性例外，全版審查尚未完成，不可發佈。**

**目前用候選版，等 fast-common 定案**（`f4ea94599a9e471a42a49176963c5c0e99c1e6f5`）。已獲准繼續開發與合併。**PR 與主線檢查會建鑰，調整前禁止開 PR（含草稿）或合併。** 仍須等[定案](https://github.com/cct08311github/fast-common/pull/1)、全版審查及必要檢查通過。首版限[免安裝版](design.md#5b-免安裝版)，未獲准發佈。FastSetup 擱置，**不可建立任何金鑰，包含測試金鑰**。

## 目前進度（2026-12-29）

- [分工](suite.md#claude-與-codex-的分工)與[接力規則](relay.md)。
- [截圖文字辨識](design.md#複製截圖文字)未啟用，不含引擎與模型。Ctrl+T 提示並保留選區與剪貼簿，Enter 或 Ctrl+C 複製圖片。見 `tools/使用說明.txt`。
- `crates/app/src/ocr.rs` 只送遮蓋後的選區。`clipboard_text` 驗證 `testcases/ocr.json` 92 例。已模擬高縮放、單行、跨螢幕、取消、逾時、異常退出與清空剪貼簿時失焦。空白回覆須核對退出狀態。未實測讀字。
- [`8290529` 通過](https://github.com/cct08311github/fast-hub/actions/runs/52525737894)。FastHub 三套件 Rust 測試 Linux 154 項、Windows 172 項，Python 各 20 項。含免安裝版、剪貼簿重試與提示、`--request` 啟動、轉送、逾時與拒絕。再次啟動只在找不到管道時重試。供應鏈、授權檔和[公開檢查](https://github.com/cct08311github/fast-hub/actions/runs/52525737873)通過，未上傳成品。
- 全版審查逐檔核對 `git ls-files`，補審排除項。含 OCR、`crates/core/src/text.rs`、`tools/sign_on_mac.swift`、`4634fa7..e3696d9`、PR 9 後續修正與 PR 10、11、`crates/core/src/secret.rs`、`testcases/secret.json` 及 `docs/design.md` 密碼表。屬實未修不確認收據。

## 下一步

1. 定案 SHA 不同就更新 `crates/{app,core,setup}/Cargo.toml`、`Cargo.lock` 及 `.githooks/pre-push` 的提交與檢查器 SHA-256。重跑 `python3 tools/licences.py` 與 `--check`，重驗 Linux、Windows。FastSetup 另驗。
2. 目標 Windows 通過 FastProbe 最嚴格隔離後，才可用 `Picker::with_ocr` 接上獨立的 FastOcr。模型限 NTFS 或 ReFS，不退回一般隔離。實測遮蓋、讀字、取消、逾時、鎖定、程序退出與剪貼簿保護。
3. 待雙方互看、修正並處理 PR 限制後，凍結提交做全版 ai-review（含安全）。須有全版收據及使用者確認的圖片清單（2 個圖示、4 張示意圖）。修改後須重驗複審。

## 未解決與待確認

- 須另獲授權調整 PR 與 `main` 檢查，全程不得建鑰。合併前同步主線、移除臨時分支設定及 `AGENTS.md` 特例，核對 `.github/workflows/check.yml` 的觸發條件並重驗。
- fast-common 需求只記於此，交 Claude。可評估共用授權工具。
- 遠端桌面全螢幕實測 Ctrl+Alt+Break 再按 Ctrl+Alt+空白鍵開本機搜尋，含無 Break 鍵、視窗模式與按鍵轉送。說明不符須修正複驗，通過後移除待確認註記才可發佈。
- Windows 待測截圖殘影、中文輸入法、跨權限貼上、鎖定通知重試、遠端中斷、登出、長按 Enter、登入啟動與更新中斷。Wine 不能代替實機。
- FastSetup 恢復後再處理 `actionlint` 的 `SC2155` 與 `make_release.py` 不加 `--test` 的驗證，金鑰須另獲授權。
- 發佈前核對版本與說明範例。合併後從同次檢查取 zip、指紋、下載頁文字與 `.pdb`，重算指紋並核對下載頁。成品 90 天後刪除，符號檔須長期另存，不公開，位置待定。

[保險箱決議](suite.md#密碼保險箱)仍有效。已試做法見[舊紀錄](https://github.com/cct08311github/fast-hub/blob/f01fb38bbf9dbd24cfdebcabae025dc9556820b3/docs/HANDOFF.md)。
