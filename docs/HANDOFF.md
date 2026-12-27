# FastHub 與 FastSetup 交接

**接力棒：** 進行中，Claude，2026-12-27 20:35。工作分支：claude/project-thread-u2b89o。

最後更新：2026-12-27，Claude。接手與交棒的步驟見 [relay.md](relay.md)。

## 已完成

- FastHub `crates/app`：搜尋、剪貼簿、截圖、設定、系統匣、錯誤日誌。畫面用 fast-ui。
- FastSetup：驗章、版本規則、替換與中斷復原、更新自己、移除、錯誤日誌。只有命令列。
- 錯誤日誌：兩個程式都用 fast-common 的 `fast-log`。FastSetup 只有一般權限的部分寫日誌，因為日誌資料夾使用者改得到；錯誤經 `?` 時自動記下，只顯示不往上傳的要呼叫 `note` 或 `note_error`。結束代碼的意思見 `docs/design.md`。
- fast-common 全部固定用 `3778f46`（未合併；其中 `log/` 經 Fable 與 Gemini 審查）。
- 測試：`crates/app/tests/windows.rs` 像使用者一樣操作整個程式，會占用鍵盤、滑鼠與剪貼簿，要加 `--ignored` 才跑。檢查 `rust (windows-latest)` 每次都在真正的 Windows 執行它，併入日誌後的 `74d6b1e` 通過，`setup` 的安裝測試也通過。試用檔是該次檢查的成品「FastHub」。

## 審查狀態

- Fable：全部程式審過，含安全；`crates/app` 等新程式兩輪，意見都已處理。沒有再送複查的是 `c514e27`（最後三個輕微問題的修正）。PR 7 的 FastSetup 日誌接線由 Claude 審過，Gemini 只審過較早的一版。
- **待 Gemini 審查**：除 `log/` 的接線外，全部程式都還沒送出，沒有任何審查結果。送審前的預檢會把 `docs/design.md` 的密碼規則表與 `crates/core/src/secret.rs` 裡的金鑰開頭樣式當成憑證而擋下；那些是偵測規則。
- Claude 與 Codex 互看：還沒做。

## 未在真正的 Windows 驗證

截圖是否拍到剛關掉的 FastHub 視窗；中文輸入法下的單鍵操作；對以管理員開啟的程式貼上；鎖定、遠端中斷與登出；重新登入後自動啟動；更新途中斷電。

## 下一步

1. 送 Gemini 審查，查證並修正意見。
2. FastSetup 的畫面與更新清單，從 FastHub 的設定開啟。
3. 小項：FastSetup 畫面用十進位顯示結束代碼，日誌用十六進位，改成一致。
4. 截圖文字辨識，等 fast-common 的 FastOcr 可用。
5. 第一個正式版前：確認 Mac 的命令列能用 Secure Enclave 簽章；準備離線金鑰的簡短步驟，由使用者在不上網的機器親自產生。兩把公鑰都要放進第一個正式版，事後補來不及。**建立金鑰要先得到使用者同意，不可自行建立。**

## 已試過，不要重做

- 在 Wine 試用時，隱藏的視窗不會馬上從畫面消失，所以會出現在截圖裡；`DwmFlush` 在那裡沒有作用。這不是程式的錯，真正的 Windows 要另外看。
- Wine 沒有 Segoe UI 時 fast-ui 無法開始，要先放入字型並登記。

## 已定案，不重議

| 決定 | 原因 |
|---|---|
| 共用搜尋不列出密碼；筆記與保險箱不共用一把主密碼 | 一邊外洩會連累另一邊 |
| 共用搜尋不另建索引；筆記的結果由 FastNotes 自己的面板顯示，不回傳標題與筆數 | 不外洩內容 |
| FastRemote 沒開就不列主機 | 不為搜尋啟動程式 |
| 發佈金鑰用 ECDSA P-256，放 簽章專用的 Mac 的 Secure Enclave，另備一把離線金鑰 | 清除或重灌那台 Mac 會毀掉金鑰 |
| 以可以記錄剪貼簿、擷取螢幕、取得管理員權限為前提設計 | 資安軟體是否實際擋下，等完整版測試時確認 |

## 未解決與待確認

- fast-common 的 Rust 部分鎖在未合併的提交 `3778f46`，合併後要換。
- 遠端桌面全螢幕時，全域快速鍵是否有效，還沒驗證。
- `docs/suite.md` 與 `docs/plans/` 從 2026-12-24 起是整套工具設計的唯一版本；先前 claude.ai 上的文件只當歷史紀錄。
