# FastHub 與 FastSetup 交接

**接力棒：** 進行中：Codex（2026-12-29 18:21 UTC+8）。[Issue #13](https://github.com/cct08311github/fast-hub/issues/13) `codex/13-fasthub-portable` 換用 fast-common 候選版。基底 `f01fb38` 含 PR 9、10、11。

**不可發佈。** 主線與分支均未通過全版審查。首版只出[免安裝版](design.md#5b-免安裝版)，發佈須獲使用者同意。FastSetup 擱置，**不可建立任何金鑰，包含測試金鑰**。

## 目前進度（2026-12-29）

- [分工](suite.md#claude-與-codex-的分工)與[接力規則](relay.md)。七個工具歸 Codex，fast-common 歸 Claude。
- [截圖文字辨識](design.md#複製截圖文字)未啟用，不含引擎與模型。Ctrl+T 提示並保留框選與剪貼簿。Enter 或 Ctrl+C 仍複製圖片。見 `tools/使用說明.txt`。
- `crates/app/src/ocr.rs` 只送遮蓋後的選區。加入同版 `fast-ocr` 格式函式庫並重產授權檔。`clipboard_text` 驗證 `testcases/ocr.json` 的 92 筆案例。模擬高縮放、單行選區、失焦、逾時、取消、異常退出與剪貼簿保護。尚未實測讀字。
- [`09ddf2a` 檢查通過](https://github.com/cct08311github/fast-hub/actions/runs/52497167716)。Rust 測試 Linux 151 項、Windows 166 項，Python 各 20 項。Windows 剪貼簿、解壓與操作、供應鏈、授權檔及[公開檢查](https://github.com/cct08311github/fast-hub/actions/runs/52497167717)通過。依 [AGENTS.md](../AGENTS.md) 只測 FastHub 三套件。跳過 FastSetup，未上傳成品。`test_release.py` 不建金鑰。
- 雙方尚未互看。全版審查逐檔核對凍結版 `git ls-files`，補審排除項目。須含 OCR、`crates/core/src/text.rs`、`tools/sign_on_mac.swift`、`4634fa7..e3696d9`、PR 9 後續修正與 PR 10、11、`crates/core/src/secret.rs`、`testcases/secret.json` 及 `docs/design.md` 密碼表。屬實未修不確認收據。

## 下一步

1. 目標 Windows 通過 FastProbe 最嚴格隔離後，才可用 `Picker::with_ocr` 接上獨立的 FastOcr。模型限 NTFS 或 ReFS，不退回一般隔離。實測遮蓋、讀字、取消、逾時、鎖定、程序退出與剪貼簿保護。
2. fast-common 暫用 `3778f46`。定案後更新 `crates/{app,core,setup}/Cargo.toml`（含 `fast-ocr`）與 `Cargo.lock`。重跑 `python3 tools/licences.py` 及 `--check`，再驗證 Linux、Windows。FastSetup 須另行驗收。
3. 先處理下列 PR 限制。雙方互看並修正後凍結提交，執行全版 ai-review（含安全）。有修改須重驗複審。互看完成、使用者確認圖示清單、最終版有全版收據、必要檢查通過且獲授權才可合併。

## 未解決與待確認

- PR（含草稿）與 `main` 檢查會建立測試金鑰，禁止觸發。先另獲授權，確保流程調整本身及往後的 PR、主線推送均不建立金鑰。再 `git fetch origin`、同步主線、移除臨時分支設定，核對 `git diff origin/main -- .github/workflows/check.yml` 並重驗。無差異不代表可開 PR。
- fast-common 需求只記於此，交 Claude。可評估共用授權工具。
- 遠端桌面全螢幕實測 Ctrl+Alt+Break 再按 Ctrl+Alt+空白鍵開本機搜尋，含無 Break 鍵、視窗模式與按鍵轉送。說明不符須修正複驗，通過後移除待確認註記才可發佈。
- Windows 待測截圖殘影、中文輸入法、跨權限貼上、鎖定通知重試、遠端中斷、登出、長按 Enter、登入啟動與更新中斷。Wine 不能代替實機。
- FastSetup 恢復後再處理 `actionlint` 的 `SC2155` 與 `make_release.py` 不加 `--test` 的驗證，金鑰須另獲授權。
- 發佈前核對版本與說明範例。合併後從同次檢查取 zip、指紋、下載頁文字與 `.pdb`，重算指紋並核對下載頁。成品 90 天後刪除，符號檔須長期另存，不公開，位置待定。

[保險箱決議](suite.md#密碼保險箱)仍有效。定案、待測、舊審查與已試做法見[接手前紀錄](https://github.com/cct08311github/fast-hub/blob/f01fb38bbf9dbd24cfdebcabae025dc9556820b3/docs/HANDOFF.md)。
