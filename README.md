# 手開發票影片整理

把本機 MP4／MOV 的發票截圖、人工核對的欄位和原圖文字層整理成一份可搜尋 PDF。專案依《離線手開發票影片轉可搜尋 PDF｜Rust 工程開工說明書》v1.0 開工。這是開發版，Windows 可攜包以手冊第 16 章的驗收結果為準。

按「重新切張」可回到影片播放，拖曳時間軸後擷取為新頁，也可替換選取頁。「辨識這張」會先在票面定位欄位，再帶入待核對值。欄位覆核可以直接手輸，也可在「批量覆核」中調整各欄並確認勾選的修改。匯出前會列出所選頁面的待確認欄位，點一下就能回到該張截圖與欄位。開發與展示使用清楚標示的合成資料，實票在本機處理。[開發隱私規定](PRIVACY.md)

## Windows 下載與使用

1. 下載 Windows 10／11 x64 的 `InvoiceCapture-Offline.exe` 並雙擊。已包含 FFmpeg、本機 OCR 模型與執行階段。也可完整解壓同版本的可攜 ZIP，再開啟 `InvoiceCapture.exe`。[GitHub Releases](https://github.com/yung13yubabie/invoice-capture/releases)
2. 匯入本機影片，選擇影格、核對欄位，再確認保留頁數並匯出 PDF。辨識失敗時可以手動輸入票面原文。
3. 單檔版本會在啟動時展開隨附資產，正常關閉後清理本機暫存。[下載、授權及驗證](WINDOWS-PREVIEW.md)

預覽與擷取依影片的顯示比例及旋轉資訊處理。覆核時預設顯示原圖，完成四角裁切後可在原圖與校正圖之間切換。欄位框會隨目前畫面和縮放對位。

## PDF 匯出

每頁只呈現一張所選發票截圖。人工確認的欄位、覆核狀態與影片時間寫進每頁的 XMP；有框位的確認值可以用 PDF 閱讀器搜尋。匯出選項支援單檔、每份固定頁數的分批輸出，以及按左側清單編號指定頁面，例如 `1,3-5`。分批輸出會在選定位置建立一個資料夾。

「匯出 Excel」可選一般欄位表，或依大平台樣本產生主檔與明細兩張欄位對照表。兩個選項都只使用已核對欄位。手開票與電子發票證明聯各有匯入流程。[文中 WSTP 匯入排查](docs/wstp-import.md)

「清晰度增強」可在覆核區預覽，也可在匯出時套用。程式在本機針對截圖亮度輕度降噪和銳化，輸出保留原尺寸及欄位位置。[PDF 結構與驗證](VERIFICATION.md)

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

辨識會在本機等比例放大小字欄位，並比對最多兩個鄰近影格。只有位置、欄位影像相近且較清晰的影格會參與辨識。程式用文字框位置區分欄名和讀值，統編只預填八位數字並保留前導零。讀值模糊或衝突時留待人工確認。「辨識原文」可以展開比對，人工輸入依原文保留。換幀、旋轉或調整四角會使舊欄位證據過期。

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
