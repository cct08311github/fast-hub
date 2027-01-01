# FastHub 與 FastSetup 交接

**接力棒**　進行中（送審凍結），Codex，2027-01-01 23:01 +08:00。[#19 登記](https://github.com/cct08311github/fast-hub/issues/19#issuecomment-8282714856)，分支 `codex/19-windows-acceptance`。目標 1.0.0.1。核對最終提交驗收及 PR 後才可合併。主線會自動發佈，結果以 PR 和下載頁為準。

1.0.0.0 先發佈後補驗的例外不延用。待辦在 [#17 到 #21](https://github.com/cct08311github/fast-hub/issues)。版本號規則見 [release.md](release.md#版本號)。

**範圍**　只出 [FastHub 免安裝版](design.md#5b-免安裝版)。FastSetup 擱置，不可建立任何金鑰，含測試金鑰。依 [AGENTS.md](../AGENTS.md) 的無金鑰清單測試。禁止全工作區測試、FastSetup 整合測試、`test-key` 與安裝演練。先查實際工作流程，舊主線 `f01fb38` 會建鑰。

## 目前進度

- 版號以 `.cargo/config.toml` 的 `FAST_VERSION` 為準。FastSetup 仍為 0.1.0。免安裝版不啟動安裝工具，更新採整個資料夾更換並保留備份。
- [fast-common](https://github.com/cct08311github/fast-common/pull/1) 固定 `f60e38acaaefc259b5db16d2c0125065ba5cc706`。答案前有 4 位元組長度。FastPdf 1.8.2 起才傳要求。FastVault 普通啟動，鎖定不啟動已關閉的工具。見[啟動案例](../testcases/launch.json)。
- #17 修正長按刪除、釘選提示、寬螢幕筆記面板及封裝檢查。兩份隨附授權已與工具鏈核對。[PR #23](https://github.com/cct08311github/fast-hub/pull/23) 已合併至 `7286867`。
- 本批獨立 Code Review 和安全檢查已完成。首輪全版與差異已有回覆。限時豁免的 ai-review 補審未列為通過。

## 暫停修改

- 截圖文字辨識未啟用，不含引擎或模型。Ctrl+T 只提示，保留選區與剪貼簿。待目標 Windows 通過 FastProbe 最嚴格隔離後，另行確認 FastOcr 與 `Picker::with_ocr`。模型限 NTFS 或 ReFS，不退回一般隔離。
- 跨工具搜尋暫停新開發。保留既有詢問與面板，搜尋文字仍可能傳給已開啟的工具。兩項都保留原始碼，列入全版審查。

## 下一步

1. 合併前重驗五項必要檢查。Windows 操作測試只用隔離的空白桌面。新版本重驗使用說明、授權清單、封裝與回復流程。
2. 限時豁免到期後恢復原規則。發佈前須全版 ai-review 含安全，以 `git ls-files` 核對，含 OCR、`text.rs`、`sign_on_mac.swift`、`4634fa7..e3696d9` 及 PR 9、10、11、15。過去先合併再補審的例外不適用本次。僅 `secret.rs`、`secret.json` 及 `docs/design.md` 密碼表的預檢命中行獲准本機補審。核對收據和圖片清單。最多三輪，低風險一次決定。
3. 合併及發佈前分別核對本次授權和同一版本的驗收與審查。發佈由主線檢查通過後自動進行，見 [release.md](release.md)，發佈後核對 ZIP、指紋與下載頁。符號檔不保留。

## 未解決與待確認

- 本批核准後驗的 #18 遠端桌面全螢幕快速鍵，以及 #19 截圖殘影、注音與倉頡完整相容性，均留票。不要移除使用說明的待確認註記。
- [#19 首次 Windows 驗收](https://github.com/cct08311github/fast-hub/actions/runs/53154317484)在 `f0d9767` 通過。確認同權限貼上成功、低權限子程序被拒、長按 Enter 只複製、連續刪除與釘選復原、中文輸入、註冊重試、啟動參數、登出標記及更新失敗整份還原。工作區寬度和工作階段通知採指定值，未實際鎖定或斷開桌面。跨權限僅限這條驗收分支及其 PR。
- 私有 Windows 建置環境和實機時段待定。共用需求依[分工](suite.md#claude-與-codex-的分工)和[接力規則](relay.md)記在此處。
