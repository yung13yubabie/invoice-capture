# 手開發票影片整理 Windows x64 開發預覽

下載 `InvoiceCapture-windows-x64-preview.zip` 並完整解壓縮，保留同層的 `fonts` 資料夾，再開啟 `InvoiceCapture.exe`。`InvoiceCapture.exe` 也可單獨下載，用於替換同一預覽版本解壓後的執行檔。繁中介面與 PDF 匯出使用包內附的 Noto Sans TC 字型。

- **影片匯入**需另外取得支援 HEVC 的 Windows x64 FFmpeg 7 CLI，將 `ffmpeg.exe` 放在 `InvoiceCapture.exe` 同層，或將 FFmpeg 加入系統 `PATH`。[FFmpeg 下載頁](https://ffmpeg.org/download.html#build-windows)
- **本機 OCR**需在 `InvoiceCapture.exe` 同層建立 `models` 資料夾，放入 Windows x64 ONNX Runtime 1.24 CPU 動態庫 `onnxruntime.dll` 及其所需同版 DLL，再放入下表三個模型資產。程式會驗證模型和字典雜湊。未備齊 OCR 資產時，可人工核對後匯出搜尋 PDF。[ONNX Runtime v1.24.2](https://github.com/microsoft/onnxruntime/releases/tag/v1.24.2) · [OAR-OCR v0.7.0 模型](https://github.com/GreatV/oar-ocr/releases/tag/v0.7.0)

| 放入 `models` 的資產 | SHA-256 |
| --- | --- |
| `pp-ocrv6_small_det.onnx` | `d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e` |
| `pp-ocrv6_small_rec.onnx` | `5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634` |
| `ppocrv6_dict.txt` | `b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d` |

ZIP 內的 `licenses` 收錄第三方套件授權與聲明。`SHA256SUMS.txt` 列出執行檔和 ZIP 的 SHA-256。可在 PowerShell 用 `Get-FileHash .\InvoiceCapture.exe -Algorithm SHA256` 檢查執行檔。

預覽版已在 Linux 以合成影片驗證 HEVC、欄位 OCR 和可搜尋 PDF 流程。乾淨 Windows x64 環境、真實手寫發票、中文輸入法、高 DPI 與斷網首啟仍待驗收。發行執行檔未做 Authenticode 簽章。
