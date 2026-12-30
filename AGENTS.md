# FastHub 與 FastSetup：給開發代理的說明

Codex 直接讀這份檔案；Claude Code 經由 `CLAUDE.md` 讀同一份。只改這裡，不要在 `CLAUDE.md` 另外寫規則。

> **這是公開儲存庫。** 程式、提交、PR、測試輸出與文件任何人都看得到。不可出現公司名稱、個人資料、使用者電腦的細節或內部路徑，也不可寫出未修正的安全問題。

啟動中心：共用搜尋、剪貼簿與截圖；另含負責安裝與更新的 FastSetup。Rust：`crates/core`（規則，不含畫面）、`crates/win`（Windows 呼叫）、`crates/app`（FastHub 的畫面與操作）、`crates/setup-core` 與 `crates/setup`（FastSetup）。設計的唯一版本是工作分支的 `docs/design.md`。

本庫也存放整套工具的設計：`docs/suite.md`，以及三個公開工具的完整計畫 `docs/plans/`。

**主責：** Codex（2026-12-29 起）

**工作分支：** 依 [接力棒](docs/HANDOFF.md) 核對未結 Issue 與分支。新工作從最新 `origin/main` 開 `codex/` 分支，目標 `main`。

**現況與下一步：** [docs/HANDOFF.md](docs/HANDOFF.md)

## 建置與測試

第一個正式版只出免安裝版，發佈前須另得使用者同意。FastSetup 擱置期間不可建立任何金鑰，包含測試金鑰。不要執行全工作區測試、`fastsetup-core` 整合測試、`test-key` 建置或安裝演練。恢復這些步驟須另獲授權。

PR 與 `main` 使用相同的無金鑰檢查。開 PR 前要先看 Windows 結果時，在自己的分支手動執行：`gh api -X POST repos/{owner}/{repo}/actions/workflows/check.yml/dispatches -f ref=<分支>`。推送、開 PR（含草稿）與合併前，先核對實際觸發的工作流程。舊分支可能仍會建鑰。

- Linux 與 Windows 都跑 `cargo fmt --check` 和 `cargo clippy --locked --workspace --all-targets -- -D warnings`。
- FastHub 用 `cargo test --locked --release -p fasthub -p fasthub-core -p fasthub-win`，Windows 另驗免安裝包與視窗操作。
- FastSetup 只跑 `cargo test --locked --release -p fastsetup-core -p fastsetup --lib --bins`。Windows 的 `setup` 仍須執行 `cargo build --locked --release -p fastsetup` 和 `python tools/check_exe.py target/release/FastSetup.exe`。不安裝、不上傳安裝程式。
- `cargo deny --locked check`、`python3 tools/licences.py --check` 及公開內容檢查（本機 `.githooks/pre-push tree`，CI `.githooks/pre-push github`）。
- 封裝及授權測試用 `python3 tools/test_release.py`、`python3 -X utf8 tools/test_portable.py` 和 `python3 -X utf8 tools/test_licences.py`。
- Windows 程式碼也可以在 Linux 做靜態檢查：`cargo clippy --locked --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`（需要 `gcc-mingw-w64-x86-64` 與 `rustup target add x86_64-pc-windows-gnu`）。

## 這個儲存庫要注意的事

- **合併到 `main` 時，若 `tools/下載頁.md` 的第一行寫了還沒發佈的版本號，會自動發佈。** 平常保持 `## 尚未發佈`。改成版本號前要先完成全版審查並取得使用者同意，步驟見 [docs/release.md](docs/release.md)。
- FastSetup 固定用 Rust，不依賴 fast-ui，即使日後 FastHub 改用 C#。FastHub 不解析發佈檔，由 FastSetup 列出更新。
- 正式版目前沒有公鑰，會拒絕所有安裝，這是刻意的。測試金鑰只在 `test-key` 建置出現，檢查會擋下含測試金鑰的程式。
- 規則的案例存成 `testcases/` 的資料檔，兩種語言都能用；改規則時先改案例。
- 全域快速鍵只預設 Ctrl+Alt+空白鍵。Ctrl+Alt+V 會搶走 Excel 的選擇性貼上，不可預設。

## 接力規則（八個儲存庫相同）

Claude 與 Codex 依 [工具分工](docs/suite.md#claude-與-codex-的分工) 開發，只靠儲存庫內容交接；沒推上 GitHub 就等於沒做。使用者說「接手」或「交棒」，或第一次在這裡開工時，先讀 [docs/relay.md](docs/relay.md) 並照步驟做。平常記住：

- 先看工作分支 `docs/HANDOFF.md` 的「接力棒」。寫著對方進行中，就不要在這個分支提交。
- 推送前要啟用檢查：`git config core.hooksPath .githooks`。被擋下時改掉那個提交，不可用 `--no-verify` 跳過。
- 小步提交並推送。不強制推送，不改寫已推送的歷史，不刪對方的分支。
- 任何一方都不可自行發佈。
- `docs/HANDOFF.md` 只寫現況、下一步與待確認，目標 4 KB 內；歷程放別的檔案。

## 審查與交付（七個工具相同）

使用者 2026-12-29 訂的規則，和其他段落衝突時以這裡為準。分類、收據與送審的細節看共用 `ai-review` 技能的最新說明。

1. **順序：** 本機測試與自審 → Code Review → 安全檢查 → `ai-review` → 交付。Code Review 由沒參與撰寫的審查者做，沒通過不送審。只有程式變更需要 Code Review，純文件不用。
2. **每個發現先對照程式查證，再分三類：**
   - 必修：屬實，而且是中風險以上、可能遺失資料或憑證外洩。修完才能往下走。
   - 低風險：屬實，影響低或極低。送審前發現的直接修。送審後才發現而且只剩這類時，不為它多送一輪，列一份編號清單（標明哪些涉及安全）讓使用者一次決定。
   - 不擋交付：查證不成立、純建議，或與本次變更無關的既有問題。記一句理由就好。既有問題若是中風險以上的安全漏洞、可能遺失資料或憑證外洩，仍算必修。
3. **最多三輪：** 一輪的意見收齊、一次修完，才送下一輪。第三輪仍有必修，或同一問題修了兩次仍是必修，就停下來問使用者。不可調低分類來過關。
4. **合併和發佈前先問使用者。** 審查通過不等於同意。以前同意過的版本，動手前也再問一次。
5. **發佈前的全版審查不減：** 每個正式版本的全部程式碼（含安全審查）都要以 `ai-review` 審過，由哪一層模型審都算。撰寫方自己檢查不算。記錄審查方、涵蓋的提交與結果。還沒通過時，在交接文件標明「待審」，不可發佈。
6. **不外送**機密、憑證、個資或客戶資料。
7. **完成後先說結論，** 再說測試結果、審查結果、送了幾輪，以及還沒完成的事。

開 PR（含草稿）、轉成可審查、合併與發佈前，都要有該差異的有效審查收據。

## 使用者的長期規則（八個儲存庫相同）

- 用繁體中文回覆使用者。複雜工作先給步驟計畫；交付前自我檢查並修正。
- 安全是必要條件，做不到就不交付該功能。不說「沒有弱點」，只說通過哪些測試、還剩什麼風險。
- 直接推進，不逐步請使用者確認。只有安全或資料損壞問題、不可復原的動作、只有使用者能做的事才打擾。
- 功能完整、介面精緻，而且審查完成後，才請使用者測試一次，並附一份短清單。
- 架構保持簡潔：每件功能只有一個負責的工具，共用的放 `fast-common`，不重複做，也不預先做用不到的抽象。
- 速度要用實測數字，並附上環境；沒有同機比較前，不說比某軟體快幾倍。
- 回報完成前要實際驗證：照本檔「建置與測試」跑過，回報寫出跑了哪些指令與各自的結果。只能在 Windows 檢查的項目還沒跑時，寫「未在 Windows 驗證」，不可寫成完成。
- 現況要實際去查（儲存庫、PR、檢查結果、交接文件），不憑記憶。判斷失準時，先確認缺了什麼資訊，並寫出來。
- 有量化目標時，自己量測、修改、再量測，直到達標；達不到時寫明差多少、卡在哪裡。
- 不因為困難就縮小範圍。先做完整的版本；確實做不到時，說明卡在哪裡、缺什麼，不可默默交付縮小後的版本。
- 發現重複出現的維護工作（不穩定的測試、沒用到的程式、過期的文件、變慢的檢查），主動向使用者提出改成定期執行。
- 使用者的任務通常只有一句：目標、依據、徹底程度、頻率（例行工作才有）。收到後照本節的規則直接進行，不回頭問步驟。
- PR 說明與提交訊息不寫使用者的名字或電子郵件。提交用 GitHub 的 noreply 信箱。
- 公司名稱、個人資料、主機位址、帳號、密碼、使用者貼過的工作內容，任何儲存庫都不可放。測試資料一律自造。
- 所有操作都在專案目錄內，不用系統的暫存目錄。工具鏈與暫存放在不提交的 `.work/` 或 `artifacts/`。
- 下列動作要先得到使用者同意：合併、發佈、改變儲存庫的公開狀態或規則、建立或更換金鑰。

## 全家桶

八個儲存庫都是公開的。整體設計、各工具的內容與計畫在 fast-hub 的 `docs/suite.md` 與 `docs/plans/`。溝通格式只以 fast-common 的 `protocol/SPEC.md` 為準。
