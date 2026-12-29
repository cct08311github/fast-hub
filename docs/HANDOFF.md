# FastHub 與 FastSetup 交接

**接力棒：進行中：Codex**（2026-12-29 08:01 UTC+8）。[Issue #13](https://github.com/cct08311github/fast-hub/issues/13) 的工作分支為 `codex/13-fasthub-portable`，從 `main` 的 `f01fb38` 開出，已包含 PR 9、10、11。

**主線這一版尚未完成全版審查（2026-12-28）：** 使用者決定這一次先合併到 `main`、之後補審，不是審查通過。**不可從這一版發佈**；發佈前要用 `ai-review` 補審全部程式碼（含安全），並修正屬實的意見。本檔其他地方寫的合併順序與收據條件，這一次不適用，之後的合併照舊。繼續開發時從 `main` 開新分支；下面提到的舊分支可能已刪除，內容都在 `main`。

最後更新：2026-12-29，Codex。接手與交棒的步驟見 [relay.md](relay.md)。

## 已完成

- FastHub `crates/app`：搜尋、剪貼簿、截圖、設定、系統匣、錯誤日誌。畫面用 fast-ui。
- FastSetup：驗章、版本規則、替換與中斷復原、更新自己、移除、錯誤日誌、視窗與命令列（PR 8）。FastHub 的設定頁列出更新並開啟 FastSetup（PR 8）。
- 開始功能表捷徑：安裝版的 FastHub 啟動時建立，設定可以關閉；移除 FastHub 後由 FastSetup 的一般權限部分清掉捷徑與登入啟動值（PR 9）。
- 免安裝版（PR 11）：沒有 FastSetup 時不顯示「安裝與更新」；`tools/make_portable.py` 做出 zip、指紋與下載頁文字；`tools/licences.py` 產生第三方授權檔。做法與剩下的風險見 `docs/design.md` 第 5b 節。`afa9bb2` 的 Linux 與 Windows 檢查全部通過，操作測試用的是從 zip 解出來的程式。
- 錯誤日誌：兩個程式都用 fast-common 的 `fast-log`。FastSetup 只有一般權限的部分寫日誌，因為日誌資料夾使用者改得到；錯誤經 `?` 時自動記下，只顯示不往上傳的要呼叫 `note` 或 `note_error`。結束代碼的意思見 `docs/design.md`。
- fast-common 全部固定用 `3778f46`（未合併；其中 `log/` 經 Fable 與 Gemini 審查）。
- 測試：`crates/app/tests/windows.rs` 像使用者一樣操作整個程式，會占用鍵盤、滑鼠與剪貼簿，要加 `--ignored` 才跑。檢查 `rust (windows-latest)` 每次都在真正的 Windows 執行它；`setup` 執行安裝測試，並用 `tools/try_window.ps1` 操作 FastSetup 的視窗，截圖以 base64 寫在記錄裡。`141943a` 全部通過，包含捷徑、從視窗更新、Windows 的子程序測試。

## 審查狀態

- Fable：`db49db8` 以前全部程式審過，含安全；`e3696d9..3fc99fd` 也審過。沒有高風險意見，中低風險都已修。
- 外部審查：`74d6b1e`、`4634fa7` 的程式分五份審完，意見都已處理；由付費 Claude API 完成，**不算 Gemini 審查**。`crates/core/src/secret.rs`、`testcases/secret.json` 與 `docs/design.md` 的密碼規則表被預檢擋下，不在範圍內。`4634fa7..e3696d9` 的差異沒有送過。
- ai-review：`e3696d9..` 到 `eeb74b1`、`d9c08ad`、`60ff212`、`483cb6c`、`fb0e479`、`141943a` 各審過一次，由付費 Claude API 完成，都沒有高風險；最後三次也沒有中風險。查證屬實的意見都已修正，但 `141943a` 之後的修正還沒審，所以 PR 9 沒有收據、不能合併。PR 10 與 PR 11 的內容完全沒審過。
- 使用者決定（2026-12-28）：有未修的意見時不破例確認收據；儘量整合後一起審查。所以不再為 PR 9 單獨送審。
- **待審**：發佈前要以 ai-review 審完全部程式（含安全）並通過，由哪個模型審都算。
- Claude 與 Codex 互看：還沒做。

## 未在真正的 Windows 驗證

截圖是否拍到剛關掉的 FastHub 視窗；中文輸入法下的單鍵操作；對以管理員開啟的程式貼上；鎖定、遠端中斷與登出；鎖定通知登記失敗後的重試；Enter 一直按著時的提示；重新登入後自動啟動；更新途中斷電；FastSetup 視窗的真實 UAC 提示、高對比、螢幕閱讀器朗讀、換到不同縮放的螢幕、安裝中登出、連不上的網路資料夾；從系統管理員命令列執行 `install` 會被拒絕（檢查用的機器沒有分割權限）；`make_release.py` 不加 `--test` 時真正的程式能通過。

## 下一步

1. 在本工作分支更新分工與免安裝版使用說明。fast-common 的定案提交編號待補，確認後才換版並重跑 `tools/licences.py`，再做第 3 項。
2. 全部做完、Linux 與 Windows 檢查都過、提交凍結後，用 ai-review 一次審完整個版本（含安全）。收據綁定提交，審完後不要再推送；圖示檔 `crates/setup/fast-setup.ico` 的清單摘要會隨提交改變，在最後的版本請使用者確認一次。屬實的意見要修完重審，取得收據後才合併。
3. 截圖文字辨識，等 fast-common 的 FastOcr 可用。
4. 發佈免安裝版（**要先得到使用者同意**，審查也要先通過）：
   - 決定版本號並改 `Cargo.toml`（現在是 0.1.0）與 `tools/使用說明.txt` 裡的範例檔名。
   - 從合併後那一次檢查下載 `FastHub-portable`（zip、指紋、下載頁文字）與 `FastHub`（程式與 `.pdb`）。重算 zip 的指紋，確認和下載頁文字一致，再上傳 zip。
   - `.pdb` 要和那一版一起長期保存，不公開附在下載頁；檢查的成品 90 天後會刪除。放在哪裡還沒決定。
   - FastSetup 擱置，不放進發佈檔，現在不要建立任何金鑰。
5. 恢復 FastSetup 時才做：簽章工具 `tools/sign_on_mac.swift`（未審查，實際簽章還沒試過）與金鑰步驟見 [signing.md](signing.md)。兩把公鑰都要放進 FastSetup 的第一個正式版。**建立金鑰要再得到使用者同意，不可自行建立。**

## 已試過，不要重做

- 從 PowerShell 腳本用 UI Automation 時，控制項全部變成 Pane：第一次呼叫要經過反射，做法在 `tools/try_window.ps1` 開頭。
- 清單的 Explorer 佈景會在空白處畫欄線，Wine 看不到，所以視窗自己把那一塊塗掉。
- 在 Wine 試用時，隱藏的視窗不會馬上從畫面消失，所以會出現在截圖裡；`DwmFlush` 在那裡沒有作用。這不是程式的錯，真正的 Windows 要另外看。
- Wine 沒有 Segoe UI 時 fast-ui 無法開始，要先放入字型並登記。

## 已定案，不重議

| 決定 | 原因 |
|---|---|
| 共用搜尋不列出密碼；筆記與保險箱不共用一把主密碼 | 一邊外洩會連累另一邊 |
| 共用搜尋不另建索引；筆記的結果由 FastNotes 自己的面板顯示，不回傳標題與筆數 | 不外洩內容 |
| FastRemote 沒開就不列主機 | 不為搜尋啟動程式 |
| 第一個正式版只出免安裝版，FastSetup 擱置 | 使用者習慣免安裝，也不想自己操作金鑰 |
| FastSetup 恢復後，發佈金鑰用 ECDSA P-256，放簽章專用的 Mac 的 Secure Enclave，另備一把備用金鑰 | 清除或重灌那台 Mac 會毀掉金鑰 |
| 以可以記錄剪貼簿、擷取螢幕、取得管理員權限為前提設計 | 資安軟體是否實際擋下，等完整版測試時確認 |

## 未解決與待確認

- `tools/licences.py` 和 fast-edit 的同名工具大半相同，日後可以考慮移到 fast-common。
- fast-common 的 Rust 部分鎖在未合併的提交 `3778f46`，合併後要換。
- 遠端桌面全螢幕時，全域快速鍵是否有效，還沒驗證。
- `docs/suite.md` 與 `docs/plans/` 從 2026-12-24 起是整套工具設計的唯一版本；先前 claude.ai 上的文件只當歷史紀錄。
