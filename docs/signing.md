# 發佈簽章的金鑰

FastSetup 只接受這兩把金鑰其中一把簽過的發佈檔。兩把的公鑰都要寫進 FastSetup 的第一個正式版，事後補來不及。

| 金鑰 | 放在哪裡 | 什麼時候用 |
|---|---|---|
| 平常用 | 簽章專用 Mac 的 Secure Enclave，匯不出來 | 每次發佈 |
| 備用 | 離線產生，加密後存在兩支隨身碟 | 只在那台 Mac 損壞、重灌或遺失時 |

**現況：兩把都還沒建立。** 使用者 2026-12-28 決定：第一個正式版只出免安裝版，FastSetup 擱置。免安裝版不需要金鑰，所以現在不要建立。恢復 FastSetup 時，在它的第一個正式版之前建立兩把就來得及，建立前要再得到使用者同意。使用者不想自己操作，下面由使用者親自做的離線步驟屆時要重新決定；替代做法是把備用金鑰放在另一台 Mac 的 Secure Enclave，還沒確認有沒有合適的機器。私鑰、密碼與金鑰檔都不可放進儲存庫、對話或任何連網的地方，公鑰可以公開。

## 平常用的金鑰

macOS 內建的命令只能建立這種金鑰（`sc_auth create-ctk-identity`），沒有能直接簽任意檔案、輸出一般 ECDSA 簽章的命令；`ssh-keygen -Y sign` 會包上自己的格式，FastSetup 不收。所以用 `tools/sign_on_mac.swift`，它只用系統內建的 CryptoKit：

```
swiftc tools/sign_on_mac.swift -o .work/sign_on_mac
.work/sign_on_mac create <金鑰檔>      # 只做一次，印出公鑰
python3 tools/make_release.py <產品> <版本> <資料夾> <輸出> -- .work/sign_on_mac sign <金鑰檔>
```

- 簽章時不要求同意，因為使用者不想每次操作。代價是：以同一個帳號在這台 Mac 上執行的程式，只要讀得到金鑰檔，就能代簽。這項設定在建立金鑰時就固定，之後要改得換新的金鑰與公鑰。
- 它只簽 `fast-release-1` 格式的發佈檔，不簽別的內容。
- 金鑰檔不是私鑰本身，離開這台 Mac 就沒有用，但刪掉它就等於失去金鑰。放在儲存庫外面，並另外複製一份。

## 備用金鑰：離線做法（恢復 FastSetup 時再決定是否採用）

需要：三支隨身碟（甲、乙放金鑰，丙只放公鑰）、紙筆，以及一台**全程不連網**的電腦。建議用 Ubuntu 隨身碟開機並選「試用」，拔掉網路線、不連 Wi-Fi，關機後不留資料。改用平常的 Mac 也能執行相同的命令，但它以前連過網，保護較弱。

1. 確認沒有網路，開啟終端機，輸入：

   ```
   cd "$(mktemp -d)"; umask 077
   openssl rand -hex 12
   ```

   把印出的 24 個字抄在紙上。這是備用金鑰的密碼，不要拍照，也不要存檔。

2. 產生金鑰。它會要你輸入密碼兩次，打剛才那 24 個字，畫面不會顯示：

   ```
   openssl ecparam -name prime256v1 -genkey -noout | openssl pkcs8 -topk8 -v2 aes-256-cbc -out fast-backup-key.pem
   ```

3. 把 `fast-backup-key.pem` 複製到甲與乙，然後退出再插回。

4. 分別用甲、乙上的那一份做一次下面的命令，把 `<隨身碟>` 換成它的路徑。照紙上的字輸入密碼，兩次印出的 130 個字必須完全相同，而且以 `04` 開頭：

   ```
   openssl ec -in <隨身碟>/fast-backup-key.pem -pubout -outform DER | tail -c 65 | od -An -v -tx1 | tr -d ' \n' | tee fast-backup-public.txt
   ```

5. 做一個檢查用的簽章，用來確認公鑰抄對了：

   ```
   printf fast-backup-check | openssl dgst -sha256 -sign <隨身碟>/fast-backup-key.pem -out fast-backup-check.sig
   ```

6. 只把 `fast-backup-public.txt` 與 `fast-backup-check.sig` 複製到丙，關機。只有丙可以插回平常的電腦。

存放：甲與乙放在兩個不同的地方，寫著密碼的紙不要和它們放在一起。三樣都不要再插進或輸入連網的電腦。

## 寫進程式之前

1. 用丙的簽章核對備用公鑰，並確認兩把公鑰不同。
2. 兩把公鑰都寫進 `crates/setup/src/main.rs` 的 `keys()`。
3. 用平常那把簽一份發佈檔，確認正式建置的 FastSetup 接受它。

備用金鑰真的要用時，在離線的電腦上簽一版換上新公鑰的 FastSetup，之後改用新的金鑰。

## 驗證到哪裡

- 已確認：簽章專用的 Mac 有 Secure Enclave；上面第 1、4、5 步的命令，以及第 2 步的加密部分，在 OpenSSL 與 macOS 內建的 LibreSSL 都能用。測試用的是 RFC 6979 公開的範例金鑰。
- 已確認：沒有簽章的命令列程式能在 Secure Enclave 建立金鑰、讀回公鑰，也不會覆寫既有的金鑰檔。那是需要同意的舊版工具，試用金鑰已刪除。
- 還沒確認：實際簽章；現在這個不要求同意的版本只確認能編譯，還沒建立過金鑰。
