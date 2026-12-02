# 手開發票影片整理 Windows x64 開發預覽

下載 `InvoiceCapture-windows-x64-preview.zip` 並完整解壓縮，保留同層的 `fonts` 資料夾，再開啟 `InvoiceCapture.exe`。`InvoiceCapture.exe` 也可單獨下載，用於替換同一預覽版本解壓後的執行檔。繁中介面與 PDF 匯出使用包內附的 Noto Sans TC 字型。

## 影片匯入

取得支援 HEVC 的 Windows x64 FFmpeg 7 CLI，將 `ffmpeg.exe` 及該建置所需的 FFmpeg DLL 放在 `InvoiceCapture.exe` 同層，或將 FFmpeg 加入系統 `PATH`。在 PowerShell 執行 `.\ffmpeg.exe -version` 可核對版本及編譯設定。[FFmpeg Windows 下載頁](https://ffmpeg.org/download.html#build-windows)

## 本機 OCR

在 `InvoiceCapture.exe` 同層建立 `models` 資料夾。從 Microsoft 的 `Microsoft.ML.OnnxRuntime` 1.24.2 CPU NuGet 套件取出 `runtimes/win-x64/native` 中的 `onnxruntime.dll` 與 `onnxruntime_providers_shared.dll`，放入 `models`，保留套件授權。ONNX Runtime 使用 Microsoft Visual C++ 執行階段。若 Windows 缺少執行階段，請安裝官方 x64 Redistributable。再將 OAR-OCR 模型發行頁的下列三個檔案放進 `models`。程式會檢查它們的 SHA-256。未備齊 OCR 資產時，可以手動確認欄位並匯出。[Microsoft 官方 CPU 套件](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime/1.24.2) · [Visual C++ Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist) · [OAR-OCR v0.7.0 模型資產](https://github.com/GreatV/oar-ocr/releases/tag/v0.7.0)

| 放入 `models` 的資產 | SHA-256 |
| --- | --- |
| `pp-ocrv6_small_det.onnx` | `d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e` |
| `pp-ocrv6_small_rec.onnx` | `5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634` |
| `ppocrv6_dict.txt` | `b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d` |

ZIP 內的 `licenses` 收錄第三方套件授權與聲明。`SHA256SUMS.txt` 列出執行檔和 ZIP 的 SHA-256。可在 PowerShell 用 `Get-FileHash .\InvoiceCapture.exe -Algorithm SHA256` 檢查執行檔。

預覽版已在 Linux 以合成影片驗證 HEVC、欄位 OCR 和可搜尋 PDF 流程。乾淨 Windows x64 環境、真實手寫發票、中文輸入法、高 DPI 與斷網首啟仍待驗收。發行執行檔未做 Authenticode 簽章。

## 單一離線 EXE

單一下載檔可用離線安裝程式一次帶齊依賴，使用者即可從同一個安裝檔取得解碼器、OCR 與字型。發行前應鎖定 FFmpeg 的建置設定與對應原始碼、ONNX Runtime 原生 DLL 與 Visual C++ 執行階段、OCR 權重與字典各自的授權。發行驗收要用乾淨 Windows x64 做斷網首啟，實際匯入 HEVC、開啟 OCR、核對欄位並重新開啟 PDF。合成案例能驗流程，實票辨識率需用獲授權的獨立資料驗證。[FFmpeg 授權與對應原始碼](https://ffmpeg.org/legal.html) · [安裝及測試紀錄](VERIFICATION.md)

### 2026-12-02 資產查核

| 資產 | 已核對的證據 | 發行前仍需驗證 |
| --- | --- | --- |
| FFmpeg 7.1 | 候選 `n7.1.5-12-g1fdbca85aa-win64-lgpl-7.1` 附 LGPLv3；ZIP SHA-256 `b7c1c846dacca68ee4ebf5c390742c973b3d5d14a6d44b061f500d8e4ac74fc0` 與發行清單一致，`ffmpeg.exe` 為 x64 PE。 [候選資產](https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/tag/autobuild-2026-07-31-14-10) | 針對要散布的建置備齊對應原始碼、編譯設定、相依元件授權與聲明，再跑 HEVC 實測。 |
| ONNX Runtime CPU | 官方 NuGet 1.24.2 提供兩個 Windows x64 DLL，含 MIT 與第三方聲明。PE 相依包含 `MSVCP140.dll`、`MSVCP140_1.dll`、`VCRUNTIME140.dll`、`VCRUNTIME140_1.dll` 和 Windows 系統執行階段。程式在建立 OCR session 前關閉 ONNX Runtime 遙測。 [官方套件](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime/1.24.2) | 確認安裝器備齊允許再散布的執行階段，並在乾淨 Windows 實測斷網執行。 |
| PP-OCRv6 small | 偵測與辨識 ONNX 的 SHA-256 等同 PaddlePaddle 官方 Apache-2.0 模型的固定修訂。將辨識模型 `inference.yml` 的 `PostProcess.character_dict` 依原序輸出為 UTF-8、LF 分行及結尾 LF，與現用字典位元組相同。 [偵測模型](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_det_onnx/tree/28fe5895c24fd108c19eb3e8479f4ab385fbfc62) · [辨識模型與字典來源](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx/tree/b8f84f0b80c529de40b4fbb3544b84fa7233a513) | 安裝器內附模型與字典授權、來源及轉換說明，並驗證 Windows 本機載入。 |
