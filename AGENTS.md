# 開發隱私規定

開始處理資料、撰寫測試或準備發布前，請閱讀 [PRIVACY.md](PRIVACY.md)。

- 用自行產生的 Mock 測試重現問題，在檔名與展示說明標示「Mock／合成」。禁止把 Mock 當真實票據、真實手寫辨識證據或產品準確率。
- 影片、票面、OCR 文字與搜尋式 PDF 均留在本機。禁止把客戶資料送到雲端 API、標註平台、GitHub、CI、issue、PR 或其他外部服務。
- 僅提交逐一審核的原始碼、文件及核准資產。禁止把原影片、私人樣本與輸出、開發用模型／DLL、金鑰、原始診斷紀錄放入 Git。
- 提交前執行 `python3 scripts/check_staged.py`（Windows 可用 `py -3 scripts/check_staged.py`），再人工檢查暫存差異。發行附件與對外宣稱依 PRIVACY.md 分別審核。
