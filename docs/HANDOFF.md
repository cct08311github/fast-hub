# FastHub 與 FastSetup 交接

**接力棒：** 進行中：Codex，2026-12-30 01:42（UTC+8），[#13 登記 8194368032](https://github.com/cct08311github/fast-hub/issues/13#issuecomment-8194368032)。從 [PR #15](https://github.com/cct08311github/fast-hub/pull/15) 併回後的 `codex/13-fasthub-portable`（`214ba89`）接手首個免安裝正式版。合併主線及發佈前另行確認。

**審查規則已更新（使用者 2026-12-29）：** 最多三輪，只剩低風險時列清單一次決定，合併和發佈前先問。見 [AGENTS.md](../AGENTS.md) 的「審查與交付」。

**`main`（`f01fb38`）含 PR 9、10、11。先合併再補審是一次性例外，全版審查尚未完成，不可發佈。**

**fast-common 已換成[定案版](https://github.com/cct08311github/fast-common/pull/1) `f60e38acaaefc259b5db16d2c0125065ba5cc706`。** 首版限[免安裝版](design.md#5b-免安裝版)，未獲准發佈。FastSetup 擱置，**不可建立任何金鑰，包含測試金鑰**。

## 目前進度（2026-12-29）

- [分工](suite.md#claude-與-codex-的分工)與[接力規則](relay.md)。
- [截圖文字辨識](design.md#複製截圖文字)未啟用，不含引擎與模型。Ctrl+T 提示並保留選區與剪貼簿，Enter 或 Ctrl+C 複製圖片。見 `tools/使用說明.txt`。
- `crates/app/src/ocr.rs` 只送遮蓋後的選區。`clipboard_text` 驗證 `testcases/ocr.json` 92 例。已模擬高縮放、單行、跨螢幕、取消、逾時、異常退出與清空剪貼簿時失焦。空白回覆須核對退出狀態。未實測讀字。
- [`b476327` 換版後檢查通過](https://github.com/cct08311github/fast-hub/actions/runs/52567941436)。Rust 測試 Linux 154 項、Windows 191 項（含 FastSetup 單元測試 18 項），含免安裝版與視窗操作、`--request` 啟動、轉送、逾時與拒絕。`setup` 建置、供應鏈、授權檔和[公開檢查](https://github.com/cct08311github/fast-hub/actions/runs/52567943841)通過。之後只改文件與註解。
- 換版差異的 Code Review 與安全檢查由沒參與撰寫的審查者做完，沒有必修。ai-review 結果記在合併的 PR。
- `--request` 的答案前面多了 4 位元組長度，FastHub 只對 FastPdf 1.8.2 起的版本使用。FastPdf 1.8.2 發佈前必須先換到這版 fast-common，否則 FastHub 會顯示沒有回應。
- 全版審查核對 `git ls-files`，含 OCR、`crates/core/src/text.rs`、`tools/sign_on_mac.swift`、`4634fa7..e3696d9`、PR 9 後續修正與 PR 10、11。僅 `crates/core/src/secret.rs`、`testcases/secret.json` 及 `docs/design.md` 密碼表的預檢命中行獲准本機補審，其餘須正式審查。

## 暫停修改（使用者 2026-12-29 同意）

程式留著，不刪、不再修，平時的差異審查不另外送審。啟用前要審過，正式版的全版審查仍包含這些程式。發現必修問題照審查規則處理。

- 截圖文字辨識（`crates/app/src/ocr.rs`，以及 `shot.rs` 的 `Picker::with_ocr` 這一路）：正式程式還走不到，等隔離通過、FastOcr 可用再接。
- 跨工具搜尋（向其他工具詢問的部分，在 `crates/core/src/search.rs` 與 `crates/app/src/win/tools.rs`）：等其他工具接上共用溝通格式再繼續。

## 下一步

1. FastVault 目前的開發版寫 1.0.0，但還不接受 `--request`。它發佈前要先接上，否則就提高 `crates/app/src/win/tools.rs` 的 `takes_requests` 裡它的最低版本。
2. 目標 Windows 通過 FastProbe 最嚴格隔離後，才可用 `Picker::with_ocr` 接上獨立的 FastOcr。模型限 NTFS 或 ReFS，不退回一般隔離。實測遮蓋、讀字、取消、逾時、鎖定、程序退出與剪貼簿保護。
3. 先做 Code Review 與安全檢查，再做全版 ai-review（含安全）。全版收據及圖片清單確認待核對。必修未修完不確認收據。低風險要修掉，或由使用者看過清單後接受。

## 未解決與待確認

- 已移除分支特例。PR 與 `main` 走無金鑰 CI，合併前須重驗五項必要檢查。
- fast-common 需求只記於此，交 Claude。可評估共用授權工具。
- 遠端桌面全螢幕實測 Ctrl+Alt+Break 再按 Ctrl+Alt+空白鍵開本機搜尋，含無 Break 鍵、視窗模式與按鍵轉送。說明不符須修正複驗，通過後移除待確認註記才可發佈。
- Windows 待測截圖殘影、中文輸入法、跨權限貼上、鎖定通知重試、遠端中斷、登出、長按 Enter、登入啟動與更新中斷。Wine 不能代替實機。
- FastSetup 的整合及安裝測試暫停。恢復時另驗 `make_release.py` 不加 `--test` 的流程，金鑰須另獲授權。
- 發佈前核對版本與說明範例。合併後從同次檢查取 zip、指紋、下載頁文字與 `.pdb`，重算指紋並核對下載頁。成品 90 天後刪除，符號檔須長期另存，不公開，位置待定。

[保險箱決議](suite.md#密碼保險箱)仍有效。已試做法見[舊紀錄](https://github.com/cct08311github/fast-hub/blob/f01fb38bbf9dbd24cfdebcabae025dc9556820b3/docs/HANDOFF.md)。
