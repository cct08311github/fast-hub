# FastHub 與 FastSetup 交接

**接力棒：** 可接手。上一棒：Claude（2026-12-24 暫停）。工作分支：claude/project-thread-u2b89o。

最後更新：2026-12-24，Claude。接手與交棒的步驟見 [AGENTS.md](../AGENTS.md)。

## 現況

- **FastSetup 的錯誤日誌**（2026-12-27，分支 `claude/project-thread-pj7jzu`，PR 目標是工作分支，已先合併 PR 4 的省額度設定）：記在 `%LOCALAPPDATA%\FastSetup\Logs\`。用 fast-common 的 `fast-log`（固定用 `aeecc28`，在它的 PR 13），格式與「不記什麼」見它的 `log/SPEC.md`。提權的部分不寫日誌，因為那個資料夾使用者改得到；它的結束代碼由一般權限的部分以 `stage=Raised` 記下，原因在 `Program Files\Fast\_state\report.txt`。FastHub 有畫面後，也要在啟動時呼叫 `fast_log::start`。Linux 測試通過；Fable 與 Gemini 都還沒審。
- 工作分支在 `595163f`，全部檢查通過。`main` 只有 README。
- GitHub 檢查要付費，2026-12-25 起在 PR 貼標籤才跑，見 [AGENTS.md](../AGENTS.md)。標籤的觸發還沒有實際跑過，下次貼 `check` 時確認只啟動一個 Windows 工作。
- 完成：剪貼簿規則與監聽、螢幕擷取與遮蓋、搜尋結果的合併與逾時、FastSetup 的驗章、替換、中斷復原、更新自己與移除。沒有畫面。
- 審查：設計與不含畫面的程式經 Fable 兩輪審查（含安全），意見都已處理；Gemini 還沒審，要審的版本是 `2b9722f` 之後的全部程式與 `docs/design.md`。

## 下一步

1. 用 fast-ui（fast-common 的 `claude/fast-ui`，固定用 `e427e46`）建立 `crates/app`。說明在它的 `ui/README.md`，範例是 `ui/examples/minimal.rs`，搜尋框可用 `CommandList`。
2. 用 `fast_protocol::ask` 接上真正的搜尋，每個工具一條執行緒。
3. 送 Gemini 審查。
4. 截圖文字辨識，等 fast-common 的 FastOcr 可用。
5. 第一個正式版前：確認 Mac 的命令列能用 Secure Enclave 簽章；準備離線金鑰的簡短步驟，由使用者在不上網的機器親自產生。兩把公鑰都要放進第一個正式版，事後補來不及。**建立金鑰要先得到使用者同意，不可自行建立。**

## 已定案，不重議

| 決定 | 原因 |
|---|---|
| 共用搜尋不列出密碼；筆記與保險箱不共用一把主密碼 | 一邊外洩會連累另一邊 |
| 共用搜尋不另建索引；筆記的結果由 FastNotes 自己的面板顯示，不回傳標題與筆數 | 不外洩內容 |
| FastRemote 沒開就不列主機 | 不為搜尋啟動程式 |
| 發佈金鑰用 ECDSA P-256，放 Mac mini 的 Secure Enclave，另備一把離線金鑰 | 清除或重灌那台 Mac 會毀掉金鑰 |
| 使用者確認公司電腦允許記錄剪貼簿、擷取螢幕、取得管理員權限 | 資安軟體是否實際擋下，等完整版測試時確認 |

## 未解決與待確認

- fast-common 的 Rust 部分鎖在未合併的提交 `ecdac1a`，合併後要換。
- 遠端桌面全螢幕時，全域快速鍵是否有效，還沒驗證。
- `docs/suite.md` 與 `docs/plans/` 從 2026-12-24 起是整套工具設計的唯一版本；先前 claude.ai 上的文件只當歷史紀錄。
