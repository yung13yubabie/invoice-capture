# 手開發票影片整理 Windows x64 預覽

## v0.1.0-preview.7

- 收緊工具列及覆核列的間距，把更多視窗空間留給票面、值與批量操作。
- 新增大平台雙工作表的 Excel 欄位對照，主檔及明細依範本欄序輸出。紙本發票只有日期時保留日期，平台專有資訊留待確認。[WSTP 匯入排查](docs/wstp-import.md)

## v0.1.0-preview.6

- 先在整張票面定位欄名與值，再帶入待核對欄位，保留逐欄和手動框選備用流程。
- 放大欄位和主要控制項，批量覆核可按頁面和欄位篩選，並逐欄確認已選擇的修改。
- 新增已核對欄位的 Excel 對照表。[文中 WSTP 匯入排查](docs/wstp-import.md)

## v0.1.0-preview.5

- PDF 每頁顯示一張影片截圖，已確認欄位及來源時間寫入頁級 XMP，有框位的值可搜尋。
- 可以批量修改及確認勾選的候選值。匯出對話框會依選定頁面列出待確認欄位，並可直接定位。
- 支援單檔、分批和指定頁面匯出。覆核與匯出皆可選用本機清晰度增強。

## v0.1.0-preview.4

- 影片預覽、擷取與 PDF 影像採用來源的顯示比例。覆核預設顯示原圖，四角裁切完成後可切換校正圖。
- OCR 會放大小字欄位，比對位置相近的鄰近影格，再採用較清晰的區域作輔助。統編保留八位數與前導零。讀值衝突、只有欄名或無法確定格式時，可直接手動輸入。
- 同名 PDF 在確認後若發現已被修改或替換，會保留該檔並要求重新確認。PDF 缺字時可選擇另一個可嵌入的 TTF 字型。

## 單一離線 EXE

適用於 Windows 10 或 11 x64。下載 `InvoiceCapture-Offline.exe` 到本機後雙擊。這個檔案帶有主程式、FFmpeg、ONNX Runtime CPU、PP-OCRv6 small、字典、繁中字型與執行階段。

啟動器靜態連結 C 執行階段，可直接啟動；主程式及 OCR 使用隨包解開的 Microsoft Visual C++ DLL 和 Windows 內建的 Universal CRT。

啟動器每次在目前使用者的本機 AppData 建立新的暫存資料夾，展開已隨附的檔案，再啟動主程式。正常關閉後清理暫存。匯出 PDF 時請選平常使用的存放位置。整個影片與 OCR 流程在本機處理。程式目前未做 Authenticode 簽章。

有需要檢閱個別檔案或授權時，可下載 `InvoiceCapture-windows-x64-preview.zip` 並完整解壓縮，再啟動裡面的 `InvoiceCapture.exe`。ZIP 和單檔 EXE 在同一個版本使用相同程式及離線資產。

## 發行檔案驗證

`SHA256SUMS.txt` 列出兩種下載檔與對應原始碼的 SHA-256。在 PowerShell 可用下列命令核對下載的單檔。

```powershell
Get-FileHash .\InvoiceCapture-Offline.exe -Algorithm SHA256
```

發行流程會在 Windows x64 runner 從只放有封裝 EXE 和合成影片的目錄實際啟動，收窄系統 PATH，驗證 HEVC 解碼、來源影格比例、本機 OCR、單頁影像、PDF 搜尋文字與頁級 XMP。實票文字辨識率、乾淨使用者電腦上的互動介面、中文輸入法及高 DPI 需另外驗收。[驗證紀錄](VERIFICATION.md)

## 依賴來源與授權

| 元件 | 來源與版本 |
| --- | --- |
| FFmpeg | 以官方 7.1.6 對應原始碼建置 x64 CLI，啟用本機影片解碼及擷取所需的功能。FFmpeg 與 zlib 的原始碼隨同此 Release 提供，編譯設定、版本和授權在 ZIP 的 `licenses/ffmpeg`。[FFmpeg 授權說明](https://ffmpeg.org/legal.html) |
| ONNX Runtime | Microsoft CPU NuGet 1.24.2 的 Windows x64 DLL。程式在建立 OCR session 前關閉 ONNX Runtime 遙測。[Microsoft 官方套件](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime/1.24.2) |
| Visual C++ 執行階段 | 隨附 Visual Studio 2022 x64 Redist 目錄的未修改執行階段檔案。版本與雜湊在 `licenses/runtime/SOURCES.txt`。[Microsoft Visual Studio 再散布清單](https://learn.microsoft.com/en-us/visualstudio/releases/2022/redistribution#visual-c-runtime-files) |
| PP-OCRv6 small | PaddlePaddle 官方 Apache-2.0 模型；字典與辨識模型 `inference.yml` 的 `PostProcess.character_dict` 依序、UTF-8 及 LF 輸出的內容相同。[偵測模型](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_det_onnx/tree/28fe5895c24fd108c19eb3e8479f4ab385fbfc62) · [辨識模型及字典](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx/tree/b8f84f0b80c529de40b4fbb3544b84fa7233a513) |

## 本機 OCR

如果開發版或較早的 `v0.1.0-preview.2` 需要手動準備模型，請將下列三個檔案放進執行檔同層的 `models`。Windows 版 ONNX Runtime 的 `onnxruntime.dll` 與 `onnxruntime_providers_shared.dll` 位於 CPU NuGet 套件的 `runtimes/win-x64/native`，也放進 `models`。另備 Microsoft x64 Visual C++ 執行階段和支援 HEVC 的 FFmpeg 7 CLI。[OAR-OCR v0.7.0 資產](https://github.com/GreatV/oar-ocr/releases/tag/v0.7.0) · [Visual C++ Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist) · [FFmpeg Windows 下載頁](https://ffmpeg.org/download.html#build-windows)

| 模型檔案 | SHA-256 |
| --- | --- |
| `pp-ocrv6_small_det.onnx` | `d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e` |
| `pp-ocrv6_small_rec.onnx` | `5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634` |
| `ppocrv6_dict.txt` | `b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d` |

辨識失敗時仍可以手動確認欄位、保留票面原文並匯出 PDF。
