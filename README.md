# 手開發票影片整理

把本機 MP4／MOV 的發票截圖、人工核對的欄位和原圖文字層整理成一份可搜尋 PDF。專案依《離線手開發票影片轉可搜尋 PDF｜Rust 工程開工說明書》v1.0 開工。這是開發版，Windows 可攜包以手冊第 16 章的驗收結果為準。

按「重新切張」可回到影片播放，拖曳時間軸後擷取為新頁，也可替換選取頁。回到欄位覆核後可直接手輸並確認票面原文，辨識和格式檢查提供輔助。匯出前會顯示保留張數及待確認張數。PDF 包含所選發票的裁切影像，以及確認過的號碼、日期、品名與總額。開發與展示使用清楚標示的合成資料，實票在本機處理。[開發隱私規定](PRIVACY.md)

## Windows 下載與使用

1. 下載 Windows x64 預覽 ZIP 並完整解壓縮，保留 `fonts` 資料夾。單獨的 `InvoiceCapture.exe` 用於替換同一版本的執行檔。[GitHub Releases](https://github.com/yung13yubabie/invoice-capture/releases)
2. 將 Windows x64 的 FFmpeg 7 CLI 放在 `InvoiceCapture.exe` 同一層。程式會用它匯入、播放與擷取 MP4／MOV 影格。若 FFmpeg 已在系統 `PATH`，也可直接使用。[Windows 預覽與依賴](WINDOWS-PREVIEW.md)
3. 若要用本機 OCR，準備 CPU 版 ONNX Runtime 和三個 PP-OCRv6 資產，依安裝說明放到 `models`。OCR 資產缺失或辨識失敗時，仍可手動確認欄位與匯出 PDF。[OCR 檔案及 SHA-256](WINDOWS-PREVIEW.md#本機-ocr)
4. 開啟程式，選擇影片影格、核對欄位，再確認保留頁數並匯出 PDF。

### 能否只下載一個 EXE

可以做成單一離線安裝 EXE。安裝器一次放好主程式、FFmpeg、ONNX Runtime、OCR 權重、字典和字型。現行解碼器以 FFmpeg 子程序執行，OCR 則從本機載入 DLL 與模型，因此這種做法仍會在磁碟上展開依賴。`v0.1.0-preview.2` 發行的是可攜預覽，FFmpeg 與 OCR 資產依上面步驟另備。發行整合包前，需要核對各檔案的授權、相依與雜湊，並在乾淨 Windows 驗證斷網啟動、HEVC 匯入、本機 OCR 和 PDF 匯出。[打包與驗收說明](WINDOWS-PREVIEW.md#單一離線-exe)

## 在開發環境執行

使用 `rust-toolchain.toml` 固定的 Rust 1.95.0。影片原型使用支援 HEVC 的 FFmpeg 7 CLI，先從執行檔同層尋找，再查系統 `PATH`。Linux GUI 需要可用的桌面工作階段，系統檔案對話框需要 XDG Desktop Portal。

```sh
cargo run --locked --bin InvoiceCapture
cargo run --locked --bin InvoiceCapture --features onnx-ocr
```

工程人員可用下列命令確認切張時間點，再到桌面介面覆核候選截圖。

```sh
cargo run --locked --no-default-features --example inspect_video -- /path/to/video.mov
```

桌面程式使用 `fonts/NotoSansTC-Regular.ttf` 供繁中介面和 PDF 使用。從專案目錄啟動可直接找到字型，獨立複製執行檔時請同時複製 `fonts` 資料夾。

### 本機 OCR

開啟 `onnx-ocr` 後，使用執行檔同層或專案目錄下的 `models`。其中放入 OAR-OCR 對應的 PP-OCRv6 small 偵測／辨識模型、字典，以及 ONNX Runtime 1.24 CPU 動態庫。程式以本機路徑載入並驗證模型和字典，缺檔時仍可人工覆核後匯出。

| 類型 | 檔名 |
| --- | --- |
| 偵測模型 | `pp-ocrv6_small_det.onnx` |
| 辨識模型 | `pp-ocrv6_small_rec.onnx` |
| 字典 | `ppocrv6_dict.txt` |
| 動態庫 | Windows `onnxruntime.dll`，Linux `libonnxruntime.so` |

辨識值須回到相同影格的欄位框覆核。換幀、旋轉或調整四角會使舊欄位證據過期。無法確認的欄位在總覽標為「待確認」。

## 驗證

Linux 整合測試使用 FFmpeg 的 `libx265`、`drawtext` 和 Poppler 的 `pdftotext`。在已取得 Cargo 依賴的環境可以離線執行。

```sh
cargo fmt --all --check
cargo test --locked --offline --all-features
```

已有本機模型時，同時驗證合成圖欄位與 HEVC → OCR → PDF 的完整流程。

```sh
INVOICE_OCR_TEST_MODELS="$PWD/models" cargo test --locked --offline --all-features -- --include-ignored
```

現階段的實測範圍、已知限制與本機測試資產記錄見 [開工驗證](VERIFICATION.md)。

Windows 原生 MSVC 編譯會嵌入多尺寸 ICO，可用下列命令編譯 x64 執行檔。

```powershell
cargo build --locked --release --all-features --target x86_64-pc-windows-msvc
```

## 發行前要取得的驗收證據

- 用手冊指定的 `20261201_134708.mp4` 和人工標註反例核對切張、紅白聯配對、欄位定位與漏張。這次附件只有工程手冊。
- 用獨立標註集比較實際手寫發票的辨識率、修正時間和資源峰值。
- 在乾淨 Windows x64 上重跑斷網首啟、中文 IME、高 DPI、HEVC 解碼、PDF 搜尋、取消及關閉後程序樹測試。
- 鎖定發行版的解碼器、ONNX Runtime、模型與字典，完成再散布授權與資產雜湊清單。

## 字型來源

`fonts/NotoSansTC-Regular.ttf` 取自 Google Fonts 的 Noto Sans TC 可變字型，以 fontTools 4.61.1 轉成 400 字重靜態 TTF。授權為同目錄的 SIL Open Font License 1.1。上游修訂 `b950a7257470b900078f2bf3223823a8602de7e1`，原檔 SHA-256 `864727d210d54f2537bbe23b3a839436c3992af72de9322af5270897246bd44f`，靜態版 SHA-256 `c9ccc29e3af2c7524b17ce40b45ae05d854d52245e266bd680c64bf583884924`。[上游字型](https://github.com/google/fonts/tree/b950a7257470b900078f2bf3223823a8602de7e1/ofl/notosanstc) · [授權](fonts/OFL.txt)
