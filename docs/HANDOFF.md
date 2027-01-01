# FastHub 與 FastSetup 交接

**接力棒**　進行中，Codex，2027-01-01 10:46 +08:00。[#17 登記](https://github.com/cct08311github/fast-hub/issues/17#issuecomment-8271420001)。從主線 `3293750` 開出 `codex/17-release-fixes`，接續免安裝版驗收與既有問題修正。待審，暫停項目不開發新功能。

**1.0.0.0（2026-12-31）：** 使用者決定先發佈，全版審查與下面的驗收在發佈後補做，待辦在 [#17 到 #21](https://github.com/cct08311github/fast-hub/issues)。只限這一次，之後的版本仍要先審完、先問使用者。以下「發佈前」的舊敘述以這段為準。版本號規則見 [release.md](release.md#版本號)。

**待審**　首版只出 [FastHub 免安裝版](design.md#5b-免安裝版)。FastSetup 擱置，不可建立任何金鑰，含測試金鑰。依 [AGENTS.md](../AGENTS.md) 的無金鑰清單測試。禁止全工作區測試、FastSetup 整合測試、`test-key` 與安裝演練。先查實際工作流程，舊主線 `f01fb38` 會建鑰。

## 目前進度

- FastHub 1.0.0.0，以 `.cargo/config.toml` 的 `FAST_VERSION` 為準。FastSetup 仍為 0.1.0。免安裝版不顯示或啟動相鄰安裝工具。封裝核對版本、符號檔及指紋，更新採整個資料夾更換並保留備份。
- [fast-common](https://github.com/cct08311github/fast-common/pull/1) 固定 `f60e38acaaefc259b5db16d2c0125065ba5cc706`。答案前有 4 位元組長度。FastPdf 1.8.2 起才傳要求。FastVault 普通啟動，鎖定不啟動已關閉的工具。見[啟動案例](../testcases/launch.json)。
- [上次 Windows、Linux 與供應鏈](https://github.com/cct08311github/fast-hub/actions/runs/52686632347)及[公開內容](https://github.com/cct08311github/fast-hub/actions/runs/52686605613)通過的是 `3e9fac1`。前兩輪審查已收齊。本輪調整監看與貼上、釘選、截圖失敗保留選區、封裝與回復。操作測試通過才上傳候選包，停止上傳符號檔。須重驗。以 [#13](https://github.com/cct08311github/fast-hub/issues/13) 同一提交的紀錄為準。

## 暫停修改

- 截圖文字辨識未啟用，不含引擎或模型。Ctrl+T 只提示，保留選區與剪貼簿。待目標 Windows 通過 FastProbe 最嚴格隔離後，另行確認 FastOcr 與 `Picker::with_ocr`。模型限 NTFS 或 ReFS，不退回一般隔離。
- 跨工具搜尋暫停新開發。保留既有詢問與面板，搜尋文字仍可能傳給已開啟的工具。兩項都保留原始碼，列入全版審查。

## 下一步

1. 本機測試與自審，再補獨立 Code Review、安全檢查及正式審查。Python 測試為 `python3 -X utf8 tools/test_portable.py`、`python3 tools/test_release.py` 與 `python3 -X utf8 tools/test_licences.py`。Windows 操作測試只用隔離的空白桌面。
2. 合併前重驗五項必要檢查。發佈前須全版 ai-review 含安全，以 `git ls-files` 核對，含 OCR、`text.rs`、`sign_on_mac.swift`、`4634fa7..e3696d9` 及 PR 9、10、11、15。過去先合併再補審的例外不適用本次。僅 `secret.rs`、`secret.json` 及 `docs/design.md` 密碼表的預檢命中行獲准本機補審。核對收據和圖片清單。最多三輪，低風險一次決定。
3. 合併及發佈前分別核對本次授權和同一版本的驗收與審查。發佈由主線檢查通過後自動進行，見 [release.md](release.md)，發佈後核對 ZIP、指紋與下載頁。符號檔不保留。

## 未解決與待確認

- 遠端桌面全螢幕實測 Ctrl+Alt+Break 後再按 Ctrl+Alt+空白鍵，含無 Break 鍵、視窗模式與按鍵轉送。通過後移除使用說明的待確認註記並複審才可發佈。
- Windows 實機驗收截圖殘影、長按 Enter、輸入法、跨權限貼上、鎖定通知重試、遠端中斷、登出、登入啟動及更新中斷。Wine 不能代替實機。相容工具互通與寬螢幕筆記面板待驗。
- 私有 Windows 建置環境和實機時段待定。共用需求依[分工](suite.md#claude-與-codex-的分工)和[接力規則](relay.md)記在此處。[前次交接](https://github.com/cct08311github/fast-hub/blob/3e9fac1b269a771bb7b080cc83a0010f52b34251/docs/HANDOFF.md)
