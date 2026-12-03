# AI 原型工具研究與桌面覆核設計

查閱日期為 2026-12-03。逐一核對五個工具的官方產品入口、操作說明、可取得的示範，以及輸出或分享限制。原型流程依公開說明查證。實際的發票匯入、離線 OCR、批量覆核與匯出行為皆以 InvoiceCapture 的原生桌面版本驗收。研究資料只使用公開內容。[專案資料處理範圍](../PRIVACY.md)

## Google Stitch

- **從目標到原型。** Google Labs 的示範從任務目標與裝置尺寸開始，將文字、畫面或程式碼放進畫布，以代理並行探索多個方案。畫面可以連成流程，從 Play 體驗點選後的下一步。畫布也能依裝置重新排版。I/O 更新展示文字或語音即時調整，並說明可以送到 Google AI Studio 分享、匯出至 Antigravity 接續開發，或由 Netlify 發布網頁。[Stitch 原型示範](https://blog.google/innovation-and-ai/models-and-research/google-labs/stitch-ai-ui-design/) · [即時設計與匯出](https://blog.google/innovation-and-ai/models-and-research/google-labs/stitch-updates/)
- **設計規則的交接。** `DESIGN.md` 把顏色、字級、間距、動效和元件 token 與設計理由分開。規格儲存庫示範驗證元件文字對比度、偵測 token 引用失效、比較設計版次，以及匯出 Tailwind 或 DTCG 格式。公開入口在查閱工具中轉址後未回傳可讀正文。功能取自 Google 官方示範與 `DESIGN.md` 儲存庫，規格目前標成 alpha。[規格與範例](https://github.com/google-labs-code/design.md) · [Google Labs 規格說明](https://blog.google/innovation-and-ai/models-and-research/google-labs/stitch-design-md/)
- **應用。** 批量可採資料表式配置，畫面覆核採文件與欄位雙區配置，兩者共用輸入高度、焦點描邊和狀態語彙。以「一個欄位確認後應去哪裡」與「OCR 沒有可用值時如何接手」作為原型驗收。設計 token 用 Rust UI 內既有樣式表達，產品流程仍在原生桌面操作。

## Uizard

- **生成、局部調整與操作。** Autodesigner 將產品用途和風格分開輸入。先生成多畫面草稿，再用 Generate a screen 試指定裝置及高精度或探索方案。Screenshot Scanner 會將單張 JPG、PNG 或 HEIC 轉成可編輯元素。互動可從元件拉線到目的畫面，再用 Preview 核對點擊流程。官方指南提醒嚴格指定畫面數、元件位置及複雜路徑時，生成結果可能不一致。[Autodesigner 操作、提示與限制](https://support.uizard.io/en/articles/7728147-guide-to-autodesigner) · [Screenshot Scanner](https://support.uizard.io/en/articles/7915206-using-screenshot-scanner) · [互動設定](https://support.uizard.io/en/articles/6435343-creating-an-interactive-project)
- **匯出與限制。** 匯出對話框先選全部或指定畫面、格式與倍數，再預覽即將輸出的內容。元件可個別檢視 CSS 或 React 程式碼。官方說明的全案匯出是圖片或靜態 PDF。互動預覽依賴瀏覽器連線，正式網站部署及資料庫串接超出該流程。[匯出與交接](https://support.uizard.io/en/articles/6380330-exporting-projects) · [預覽限制](https://support.uizard.io/en/articles/6435357-previewing-projects) · [產品 FAQ](https://support.uizard.io/en/articles/7925442-faq-for-all-things-uizard)
- **應用。** 批量確認和匯出都先顯示同一選集的數量、範圍與可執行狀態，正式動作直接使用這組選集。滑鼠或鍵盤點待確認欄位，要落在實際頁面與輸入格。在桌面驗收切換已勾選、全批、指定頁之後的數量與輸出結果。

## Visily

- **可查狀態。** 官方公告列出 2026-10-31 停止服務。以下流程為官方保留的歷史文件與交接方式，無法透過原服務重跑。公告建議使用者在截止前將原型匯出成程式碼、圖片、PDF 或 Figma 資料。[停止營運公告](https://www.visily.ai/blog/visily-is-shutting-down)
- **表格與分支。** 歷史瀏覽器擴充功能先選畫面尺寸與擷取範圍，再選擇匯入成靜態參考圖或可編輯線框。表格選到整張、列或欄時，工具列會顯示不同作用範圍。欄位套用功能可以分別選擇樣式、尺寸、內容或圖示。自動連接至少兩個畫面，已有連線時會先要求確認，再覆寫所選畫面的連線。[截圖轉線框](https://support.visily.ai/portal/en/kb/articles/how-to-convert-a-screenshot-into-an-editable-wireframe-with-the-visily-browser-extension) · [表格操作](https://support.visily.ai/portal/en/kb/articles/how-to-use-table-elements) · [AI 建立互動連線](https://support.visily.ai/portal/en/kb/articles/how-to-create-a-prototype-with-ai)
- **交接與應用。** 文件把可編輯畫面交接（Figma 外掛或 `.vis` 檔）與畫面程式碼交接（React、Vue 或 HTML，依選項生成固定或響應式版面）分開。InvoiceCapture 可沿用明確作用範圍和替換前提示。批次列應顯示頁次、欄位、原值或候選值、目前狀態與可執行操作。手填、已確認、空白和不適用在行為上可區分，縮小範圍時同步更新列數與確認動作。[Figma 匯出](https://support.visily.ai/portal/en/kb/articles/how-to-export-designs-from-visily-to-figma) · [程式碼匯出](https://support.visily.ai/portal/en/kb/articles/how-to-export-designs-to-code)

## Figma AI 與 Figma Make

- **工具分工。** Figma AI 文件區分畫布代理、Make 和在 Figma Design 畫布中運行程式的 code layers。Make 用提示詞或既有畫框生成互動原型，改動可以透過對話、預覽中選取元素、屬性面板或程式碼完成。官方編輯範例展示針對單一元素調整間距、顏色及文字樣式，和從版本紀錄回看先前方案。部分編輯功能依 Make 檔案介面版本而異。[Figma AI 分工](https://help.figma.com/hc/en-us/articles/23870272542231-Get-started-with-Figma-AI) · [Make 建檔與提示](https://help.figma.com/hc/en-us/articles/31304485164695-Create-a-Figma-Make-file) · [編輯與版本紀錄](https://help.figma.com/hc/en-us/articles/42009840449175-Edit-a-Figma-Make-file)
- **交接與可用性。** 官方以多人資料的 Supabase 範例解說後端流程。發布會建立網頁網址，管理選項與權限依方案而異。官方另記載可在 Figma Beta 桌面程式透過 `.figma/make` 啟動原始碼專案並用 Git 交接，查閱時為封閉測試。訓練設定依方案與工作區管理，和啟用 AI 是兩個設定。網頁原型的資料、權限和發布規則由產品驗收時另外核對。[後端與交接範例](https://help.figma.com/hc/en-us/articles/35710574222487-Beyond-the-basics-Using-Figma-Make) · [原始碼模式](https://help.figma.com/hc/en-us/articles/40789739982871-Make-in-your-local-codebase-Setup-gotchas-and-troubleshooting) · [發布與下架](https://help.figma.com/hc/en-us/articles/31304586129559-Publish-update-or-unpublish-a-Figma-Make-file) · [AI 與訓練設定](https://help.figma.com/hc/en-us/articles/17725942479127-Manage-AI-settings-and-content-training-for-your-team-or-organization)
- **應用。** 點欄位名路徑負責定位與高亮。編輯格負責改值，再獨立使用送出動作確認。把調整限制在實際選取的頁與欄位，定位和驗收時比對框選、鍵盤焦點、值與存檔結果。原型方案和原生驗收證據各自保留版本。

## 墨刀 AI

- **生成、區域調整與原生轉換。** 原型設計專家模式先輸入裝置、用途及頁面，選框可做局部修改。輸出可導入既有或新建墨刀文件。在 HTML 可視化編輯中，匯入的網頁先置於 HTML 型 AI 元件，若需各別操作元素，再轉成原生畫布元素。官方提示詞指南指出單一 HTML 的多畫面跳轉在匯入後可能只保留首屏，建議拆分畫面並明確串接。[原型 Agent 指南與畫面示例](https://modao.cc/hc/articles/474) · [多畫面和匯入限制](https://modao.cc/hc/articles/473) · [HTML 匯入與轉換](https://modao.cc/feature/html-editor/)
- **互動與交付。** AI 元件指南展示從固定表格到含滑鼠互動的圖表，可選中單一元素修改。官方交接示例用可點擊流程、規則、資料邊界和測試案例分工確認，例如把操作遭拒、取消及重複送出分為不同分支。分享文件也有連結範圍與存取權限設定，官方文件指出個人空間文件的預設分享權限可能涵蓋所有持連結者。[AI 元件](https://modao.cc/hc/articles/410) · [評審交付案例](https://modao.cc/ad/blog/ai-generated-prototype-team-collaboration.html) · [分享權限](https://modao.cc/hc/articles/349)
- **應用。** 定義每個動作的觸發條件、輸入、成功結果和失敗後回到的位置。空值、原文辨識有誤、待確認和人工確認讓觸發條件可從畫面判讀。將成功、部分可處理、錯誤及取消拆成互動驗收案例，而非單看預覽是否精美。

## 原生桌面設計的驗收對照

下表列的是可以直接驗收的設計目標。工具的公開說明負責交代取材來源，原生版功能的驗收證據由實際執行結果確認。

| 取材 | InvoiceCapture 設計目標 | 驗收方式 |
| --- | --- | --- |
| Stitch 的 token 與裝置配置 | 表單、批量列、匯出對話框共用間距、字級、焦點與狀態文字。主要按鈕和文字輸入目標至少 44 個桌面邏輯點，可點擊密集列至少 40 點。 | 在 100%、125%、150% DPI 量測實際命中區，縮窄視窗後測捲動、鍵盤焦點與完整標籤。 |
| Uizard 的指定選集與匯出預覽 | 匯出預覽列出目前選定頁數、分批數與缺項。從缺項返回原圖時保留選集。 | 準備三頁合成票面，僅選第 2–3 頁，確認缺項清單與匯出頁數同源。 |
| Visily 的表格作用範圍與替換提示 | 批次列顯示原始欄位、候選值、狀態與作用範圍，編輯與勾選分開，已完成、無候選和無值有清楚狀態。 | 同一批加入已確認、自動候選、手填草稿、不適用和空白。只勾指定候選後核對異動的欄位。 |
| Figma Make 的局部選取與版本回看 | 從欄位列一鍵跳到影像框位置與輸入焦點，必要時按欄位縮放，手動修改後可比對辨識來源。 | 關閉對話框後，確認游標到指定輸入格，高亮對應相同頁碼與時間，未誤變更整頁。 |
| 墨刀的分支與交付條件 | 保留「成功帶入」「全無可用值」「部分帶入」「取消」的獨立訊息，逐一對應可操作的下一步。 | 依序送入值可用、僅有標籤、帶雜訊及人工取消的合成案例，檢查每個狀態的回復與焦點。 |

44 點和 40 點為本桌面重構的目標，原生邏輯點與 CSS 像素需各自實測。文字狀態、鍵盤焦點的可見性及命中尺寸取材自 WCAG 2.2。[W3C WCAG 2.2](https://www.w3.org/TR/WCAG22/)
