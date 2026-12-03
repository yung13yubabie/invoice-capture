# 開工驗證

## 2026-12-02 開發環境

Rust 1.95.0、Linux x86_64、FFmpeg 7.1.5、Poppler 25.03.0、PDFium 153.0.7999.0。輸入均為合成素材。欄位範本參照手冊 S30、S31 公開樣張。

全功能組態共 19 項測試通過，含兩項需預備本機模型的實際推論測試。格式與 Clippy 檢查亦通過。

| 範圍 | 已核對的結果 |
| --- | --- |
| 影片切張 | 合成 HEVC 影片保留首尾紙面、同版不同內容、快速翻頁及回翻。回翻以疑似標記供覆核。VFR MOV 取回實際 PTS，彩色取幀依顯示旋轉。工作中取消、壞檔、空候選均有測試。 |
| 欄位隔離 | 來源已變更或紙面不同時拒收過期 OCR，人工值與確認空白有獨立狀態。紅白聯須經紙面關係核對，且完整號碼、期別與賣方證據無矛盾，才採白色存根。 |
| 本機 OCR | PP-OCRv6 small 從本機載入兩個模型與字典。合成獨立欄位與 HEVC 原幀均能讀出繁中印刷品名與前導零假號。 |
| PDF | Poppler 與 PDFium 均讀到繁中及修正後金額。驗證涵蓋文字層框位、彩色像素、跨頁總覽、同目錄安全提交，以及失敗或取消後保留原 PDF。 |
| 端到端 | 合成 HEVC 經切張、取幀、本機 OCR、欄位確認，產出一份可搜尋 PDF，並驗證來源影片的 bytes 一致。`strace -f` 在這條測試路徑觀察不到網路位址族呼叫。 |
| 桌面 | Linux Xvfb 中啟動 egui 視窗，送出正常關閉事件後程式以 0 結束。Linux 上通過 Windows x64 GNU 的桌面型別檢查。 |

## 開發環境資產

ONNX 權重及字典取自 OAR-OCR v0.7.0 上游模型資產，推論程式使用 OAR-OCR v0.7.4。Linux CPU 動態庫取自 ONNX Runtime 1.24.2 官方 PyPI wheel。這些檔案位於本環境的 `models/`，以 Git 忽略項目保留供本機驗證。正式發行的資產再散布、Windows DLL 與遙測建置配置待審核。[上游模型](https://github.com/GreatV/oar-ocr/releases/tag/v0.7.0) · [ONNX Runtime wheel](https://pypi.org/project/onnxruntime/1.24.2/)

| 檔案 | SHA-256 |
| --- | --- |
| `pp-ocrv6_small_det.onnx` | `d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e` |
| `pp-ocrv6_small_rec.onnx` | `5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634` |
| `ppocrv6_dict.txt` | `b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d` |
| `libonnxruntime.so` | `7d5242d7bfbb8b0a2c6ae4d4883adac34c883129c8091f74f3e1bc9f740b1d62` |
| `libonnxruntime_providers_shared.so` | `086ec1d5388f64153d9c63470d126693db9a182c8ce236d3a1119068471b8a0d` |

## 待取得的驗收證據

- 切張目前以 192×128 灰階及時間連續性推估紙面，四角初始框為軸對齊框。手遮擋、同框多聯、紙張彎曲與實拍召回率要用手冊指定影片校正。
- 開工版以受控 FFmpeg CLI 串流解碼，正式版解碼器編譯選項、授權和 Windows 程序樹回收仍需驗收。
- 現用 PP-OCRv6 small 已驗證合成印刷測試。真實繁中手寫、複寫紙、small／medium A/B、人工修正時間和資源峰值仍待量測。OCR 取消在一次欄位推論的安全邊界生效。
- PDF 使用 lopdf 與嵌入式 TrueType 字型，以 Unicode 對映保留可搜尋文字。現用字型對部分罕字缺字，遇缺字會提示並保留既有 PDF，需用真實票面確認字型覆蓋。
- Windows MSVC 原生 CI、EXE 圖示、中文 IME、DPI、淨機首次斷網、Windows 閱讀器和 Windows x64 可攜發行包仍待驗收。

## Windows 交叉編譯與 UI 預覽

已使用 Rust 1.95.0 從 Linux 交叉編譯 `x86_64-pc-windows-gnu` release，啟用桌面與本機 OCR 功能。驗證為 x64 PE32+ GUI 執行檔且內含多尺寸圖示資源。ZIP 通過完整性檢查，EXE 與 ZIP 均附 SHA-256。預覽包內有繁中字型及授權，FFmpeg、Windows ONNX Runtime 和模型需另備。Windows 原生執行及斷網首啟仍待驗收。[Windows 預覽與依賴](WINDOWS-PREVIEW.md)

Linux 虛擬顯示器以合成 MP4 驗證桌面拖放、候選選取與三欄畫面。影片解碼與 PDF 讀圖錯誤測試確認訊息不含輸入檔名。來源提交前另檢查 Git index、核准二進位雜湊與私人檔案排除，並檢視發行 ZIP 的實際內容。[開發隱私規定](PRIVACY.md)

本輪全功能含本機 OCR 共 22 項測試通過。新增案例驗證影片預覽定位、來源時間戳與原尺寸擷取一致、取消後釋放影片，以及不依賴 OCR 而保留手輸原文。桌面匯出測試用合成影片重開 PDF，確認排除的頁面未輸出，影像和使用者的裁切範圍一致，核心手輸欄位可以搜尋。

## 單檔 EXE 發行審查

- 更換不同影片時間的影格會清掉該頁未確認草稿。回歸測試確認其他頁及同影格幾何修正的草稿保留。
- 選定當時不存在的 PDF 路徑時，最後儲存拒絕覆寫後來建立的檔案；回歸測試確認既有位元組保留。選擇覆寫已存在檔案仍需確認。
- 啟動器按照固定清單逐檔驗證 SHA-256，解包後以絕對路徑啟動隨附程式。測試檢查完整資料、有誤的結尾和長度、單一位元故障，以及拒絕寫入已存在的檔案。
- 發行工作在 Windows x64 runner 實際啟動打包後的 EXE，經隨附 FFmpeg、PP-OCRv6 和 PDF 產生器，重新開啟輸出檢查兩頁文字與來源像素，再用破損影片驗證失敗退出。封裝測試限制 PATH，驗證暫存清理。該 runner 仍有網路；不同實機與真實發票準確率須另驗。[發行工作](.github/workflows/release.yml)

## 影片比例與欄位辨識回歸

- 合成 MOV 覆蓋非正方像素及直角旋轉，檢查同一時間的預覽、擷取、畫面比例與影格內的方形。桌面測試比對 100%、125%、150% 及 200% 縮放下的繪製和滑鼠框位。原圖可以和校正圖分開核對。
- 合成低解析度欄位以同一固定 PP-OCRv6 small 模型比較。八種測試條件的繁中印刷品名整欄正確由 3/8 至 5/8，假發票號碼維持 8/8。鄰近影格測試覆蓋清晰影格的選擇、局部內容改變及讀值衝突。這些結果的分母是合成條件，實拍手寫效果待驗收。
- 欄位規則測試覆蓋統編前導零、單獨標籤、跨欄讀值及人工輸入。桌面回歸確認空白和舊來源值都不會自動再次填入。
- 發行測試使用帶像素比例的合成 HEVC，確認打包後的 EXE 產生正確尺寸的擷取影格和可搜尋 PDF。打包同時檢查外層啟動器只依賴 Windows 系統 DLL，應用程式與隨包 DLL 的相依也會核對。[發行工作](.github/workflows/release.yml)

## 截圖 PDF 與欄位覆核

參考 PDF 的結構已在本機用 Poppler、pypdf 與 MuPDF 檢查。它是 JasperReports 經 OpenPDF 產生的 12 頁 PDF 1.5，頁面使用 A5 MediaBox 和 90° 旋轉。嵌入的 CID TrueType 字型用 Identity-H 與 ToUnicode 儲存文字層。四頁另有小型 RGB 影像與灰階透明遮罩。文件沒有 XMP 或內嵌附件。未將參考資料加入來源庫或測試素材。

新版每張發票輸出一頁 RGB 截圖，頁面上的 Unicode 文字層採 `Tr=3` 並對應已核對的欄位框。頁級 `/Metadata` 使用 XMP 與命名空間 `urn:invoice-capture:pdf:metadata:1`，記錄 `schemaVersion`、`sourceTimestampMs`、`reviewStatus` 與 `fields`。`fields` 包含欄位鍵、確認狀態、原文及可用的框位。無框確認值仍可從 XMP 讀取。文件級 XMP 記錄格式及頁數。

合成測試會重新讀取 PDF 的頁數、像素、Unicode 搜尋及 XML 欄位，並測試頁碼範圍去重、排除頁、分批匯出與既有檔案保護。本機清晰度增強以合成淡線、彩色墨跡及噪點驗證，原始解析度、拍攝模糊和真實手寫辨識效果需以實票評估。

## 實拍重現與覆核介面

在工作環境用一支獲授權的 4 秒、30 fps HEVC 旋轉影片重現。原版可擷取一張，票面未指定時整頁辨識停用。固定模板與舊全頁解析在最佳影格讀到了文字，但各自帶入 0 個欄位。新版從同一個影格帶入 1 個票號候選。十個抽樣時間點共出現兩種票號讀法，不能在沒有真值時判定正確讀法；有其他欄隔開的金額仍待人工確認。原影片的雜湊前後相同。實拍內容留在授權環境，[WSTP 匯入排查](docs/wstp-import.md)另記證明聯與 Excel 轉入的規格限制。

介面重構參考了列選集、固定欄名、較大的可點擊區、焦點回復、失敗分支及窄畫面配置。逐來源的實際文件、示例、限制與可測規則見[元件與互動研究](docs/ui-components-research.md)及[原型工具研究](docs/ui-prototyping-research.md)。Excel 回歸會重新開啟 XLSX 並檢查統編前導零、以文字保存公式形狀的手填值，以及拒絕覆寫現有檔案。
