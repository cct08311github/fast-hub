# FastHub 與 FastSetup 交接

**接力棒：** 進行中。Claude，2026-12-27 16:06（台灣時間）起。工作分支：claude/project-thread-u2b89o。

最後更新：2026-12-27，Claude。接手與交棒的步驟見 [AGENTS.md](../AGENTS.md)。

## 現況

- FastHub 主程式 `crates/app` 可以執行：搜尋、剪貼簿、截圖、設定、系統匣、錯誤日誌。畫面用 fast-ui。
- fast-common 全部固定用 `3778f46`（分支 `claude/project-thread-j934em`，未合併，也還沒審查）。
- 測試：`crates/app/tests/hub.rs`、`shot.rs` 在 Linux 就能跑。`windows.rs` 像使用者一樣操作整個程式，用 `examples/pretend.rs` 假扮其他工具；它會占用鍵盤、滑鼠與剪貼簿，所以要加 `--ignored` 才跑。在 Wine 通過；真正的 Windows 由檢查 `rust (windows-latest)` 執行。
- 審查：設計與不含畫面的程式（`2b9722f` 以前）經 Fable 兩輪審查，含安全。之後的程式，包括整個 `crates/app`，**待 Fable 審查**；全部程式**待 Gemini 審查**。

## 下一步

1. 看 Windows 檢查的結果，修正只在真正 Windows 才出現的問題。
2. 請 Fable 審查，再送 Gemini。
3. FastSetup 的畫面與更新清單，從 FastHub 的設定開啟。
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
- Gemini 還沒審過的範圍很大，要依模組分批送。
- 遠端桌面全螢幕時，全域快速鍵是否有效，還沒驗證。
- `docs/suite.md` 與 `docs/plans/` 從 2026-12-24 起是整套工具設計的唯一版本；先前 claude.ai 上的文件只當歷史紀錄。
