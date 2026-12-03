# 發票覆核介面研究

查閱日期為 2026-12-03。材料為公開範例、文件與原始碼。研究涵蓋版面、操作狀態和無障礙，並把來源所能證明的範圍與本專案的驗收目標分開。

## 元件與互動範例

### 1. Beautiful UI

查閱 Task Rows、Approval Card、Diff Table、Records Table、Filter Table 和 Selection Actions。Task Rows 把步驟、處理數和結果放在同一列，展開可讀明細。Approval Card 將選項與下一步放在一起。Diff Table 讓人看見變更，Records Table 以固定欄位供掃讀，Selection Actions 針對選中的內容顯示動作。展示站提供可見的操作範例，鍵盤和輔具需另行驗收。 [Task Rows](https://www.beautifului.dev/#task-rows) · [Approval Card](https://www.beautifului.dev/#approval-card) · [Diff Table](https://www.beautifului.dev/#diff-table) · [Selection Actions](https://www.beautifului.dev/#selection-actions)

用穩定的覆核列顯示辨識中、已有候選、已確認、無值與錯誤。批量動作附勾選數及範圍，先改值再確認。失敗時保留已取得的候選與可執行的下一步。

### 2. beUI

查閱 Before After Slider 的 Usage、原始碼、無障礙測試及公開 Skill 的元件選擇流程。控制項有名稱、可讀比例和值，方向鍵及 Home／End 可以操作。程式把觸碰方向判斷和垂直捲動分開，在減少動態效果時略過動畫。測試檢查鍵盤操作、值同步和停用時的焦點。React 與 Motion 的示例提供操作契約，桌面程式以原生控制項實作。 [Before After Slider](https://beui.dev/components/motion/before-after-slider) · [實作](https://github.com/starc007/ui-components/blob/149769ae7986dd06626c93dc0bc928492576028b/components/motion/before-after-slider.tsx) · [鍵盤測試](https://github.com/starc007/ui-components/blob/149769ae7986dd06626c93dc0bc928492576028b/tests/before-after-slider.a11y.test.tsx) · [元件選擇指南](https://github.com/starc007/ui-components/blob/149769ae7986dd06626c93dc0bc928492576028b/skills/beui/SKILL.md)

原圖與強化圖可直接切換，切換時應保留檢視位置、比例與原圖的框選座標。反覆操作的動作優先提供一般按鈕，拖曳作為補充。

### 3. Rare UI

查閱 Duration Picker 的範例、原始碼及授權。收合時呈現數值和單位，以明確按鈕進入編輯。程式由數字輸入、最大值、確認回呼與減少動態效果選項界定行為。收合寬度會依字串變化，適合畫布工具列的小型時間控制。長篇覆核表單需要固定且足夠的編輯空間。授權包含署名及散布元件的限制。 [Duration Picker](https://www.rareui.com/components/durationpicker) · [原始碼](https://github.com/swamimalode07/rare-ui/blob/93fd24e62ac8392786075a16772cf770d3b64478/components/ui/duration-picker.tsx) · [授權全文](https://github.com/swamimalode07/rare-ui/blob/93fd24e62ac8392786075a16772cf770d3b64478/LICENSE)

時間和張數標明單位。欄名放在輸入框外，讓手寫內容或預填值較長時仍能辨認欄位，編輯狀態也不推擠其他操作。

### 4. Transitions.dev

查閱 Panel reveal、Modal open/close、Skeleton loader and reveal、Error state shake，及文件中的 CSS／React 範例與 Accessibility。文件用共用時間、緩動及距離控制動態效果，並要求停用動畫後保有相同功能。縮放與晃動能在示例中強調反應。覆核情境需要讓輸入焦點、候選值和圖片框線的位置穩定。 [範例庫](https://transitions.dev/library.html) · [文件與 Accessibility](https://transitions.dev/detail.html?doc=introduction)

辨識開始、完成、取消或未取得值，以固定區域的文字、進度和可執行動作回應。若採短過渡，操作不應等待動畫，減少動態效果時仍可辨別是哪一張票及哪個欄位。

### 5. shadcn/ui

查閱 Field 的組合、Validation and Errors 及 Accessibility，Data Table 的 Row Selection、範圍及件數，Resizable 的鍵盤操作，以及 Dialog 的標題與關閉。Field 把標籤、值和欄級提示切開。Data Table 的三態頁首區分全選、部分選取與無選取，並顯示已選列數。Resizable 示範可鍵盤操作的調寬。這些是 Web 元件，桌面程式需分別驗證原生控制項。 [Field](https://ui.shadcn.com/docs/components/base/field#accessibility) · [Data Table](https://ui.shadcn.com/docs/components/base/data-table#row-selection) · [Resizable](https://ui.shadcn.com/docs/components/base/resizable) · [Dialog](https://ui.shadcn.com/docs/components/base/dialog)

加大輸入框和按鈕的實際點擊範圍。可調的覆核欄寬能留住票面以便同時核對。勾選必須明示作用於目前候選、目前篩選結果或指定頁。待確認清單可跳到對應欄位與原因。

## 設計流程與驗收方法

### 6. oil-ui 與展示站

Repo 閱讀了 SKILL 的範圍判斷、頁型與評審流程，以及 layout-and-viewport、motion 參考。展示站讀了桌面工作台、金融與帳務及多方向比較指引，並查閱 Cut 案例的設計摘要及實際展示。Cut 把預覽與時間線分工，在切點附近同時標示前後影格和各自的時間點，提供逐幀按鍵。財務案例重視資料定位及所選物件的可用動作。方法指南要求在真實視口操作，視窗像素、系統縮放與應用程式邏輯單位分開記錄。案例提供比較依據，可靠性與無障礙仍要個別驗證。 [主 Skill](https://github.com/oil-oil/oil-ui/blob/f0febcebb4cefc11069c53bc895c11cb75960f5d/SKILL.md) · [布局與視口](https://github.com/oil-oil/oil-ui/blob/f0febcebb4cefc11069c53bc895c11cb75960f5d/references/layout-and-viewport.md) · [桌面案例](https://ui.oiloil.org/zh-tw/inspiration/desktop-app-design/) · [帳務案例](https://ui.oiloil.org/zh-tw/inspiration/finance-ui-design/) · [Cut 展示](https://oil-ui-gallery.vercel.app/works/editor/live/index.html) · [視口驗收](https://ui.oiloil.org/zh-tw/guide/real-screen-blind-review/)

比較兩種結構。並排畫面便於逐欄對照，單一寬表適合集中處理跨頁候選。工作台保留並排，批量覆核使用另一個可篩選的操作空間。驗收在預設與窄視窗實際操作，框選時檢查影像比例、拖曳與回定位。

### 7. UI UX Pro Max

查閱 SKILL 的產品／技術棧判定、規則分類、設計系統及交付驗收，另外讀了 Quick Reference、Pro Rules、Design System 的 token 階層和 shadcn-accessibility。重點是欄級錯誤、按下狀態不移位、狀態有文字、焦點可見且不被遮擋。行動版另有 iOS／Android 的目標單位，桌面使用專案自己的量測基準。 [主 Skill](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill/blob/9ef93c0d87e466c23a5352ca0bc59f10c5fcca9f/.claude/skills/ui-ux-pro-max/SKILL.md) · [Quick Reference](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill/blob/9ef93c0d87e466c23a5352ca0bc59f10c5fcca9f/.claude/skills/ui-ux-pro-max/references/quick-reference.md) · [Pro Rules](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill/blob/9ef93c0d87e466c23a5352ca0bc59f10c5fcca9f/.claude/skills/ui-ux-pro-max/references/pro-rules.md) · [設計 tokens](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill/blob/9ef93c0d87e466c23a5352ca0bc59f10c5fcca9f/.claude/skills/design-system/SKILL.md)

設計目標為主要欄值約 16–18 邏輯點、常用輸入約 40–44 邏輯點高。以規律間距分隔可操作區，錯誤顯示在具體欄名旁。量測時另核對文字反差、焦點邊界與系統縮放後的實際尺寸。

### 8. Impeccable

查閱主 Skill 的操作模式及 Layout、Audit、Harden。Layout 先定讀取順序、群組與密度，再看窄視窗、長內容、縮放與焦點。Audit 分開驗收無障礙、對比度和回應式。Harden 涵蓋空白、錯誤、長值與手勢中止。Web 檢測器依賴 DOM／CDP，原生 egui 以閱讀程式和本機操作取證。自動結果應回到具體問題和可重現行為。 [主 Skill](https://github.com/pbakaus/impeccable/blob/1f09754570b3c56441a3a6af2dfb7b8e7fbe7d56/.claude/skills/impeccable/SKILL.md) · [Layout](https://github.com/pbakaus/impeccable/blob/1f09754570b3c56441a3a6af2dfb7b8e7fbe7d56/skill/reference/layout.md) · [Audit](https://github.com/pbakaus/impeccable/blob/1f09754570b3c56441a3a6af2dfb7b8e7fbe7d56/skill/reference/audit.md) · [Harden](https://github.com/pbakaus/impeccable/blob/1f09754570b3c56441a3a6af2dfb7b8e7fbe7d56/skill/reference/harden.md)

先呈現票面、目前欄和可用動作。低頻來源細節留在可展開區。用最長品名、部分勾選、無辨識值及匯出失敗等狀態測版面。字級放大後依然能閱讀、操作並追蹤鍵盤焦點。

### 9. Awesome AI Tools for UI

查閱索引的 Skills、Apps、MCP Servers & Plugins、Design Tools 和 Resources，目錄包含 README 與展示素材。索引區分設計方法、元件、原型工具和獨立驗證，將 Impeccable／UI UX Pro Max 列作 Skills，把 Transitions.dev 列作設計工具，也收錄用前後截圖驗證的 UI Verify。其證據層級是策展摘要，功能應回到個別官方文件。 [索引檔](https://github.com/maxbogo/awesome-ai-tools-for-ui/blob/c16e509e4c089abaa5ea50ce8e8d38ac5a03edd2/README.md) · [UI Verify](https://uiverify.ai/)

依任務挑資料，例如欄位無障礙讀元件規格，動態效果讀互動指引，桌面驗收以本機程式操作合成資料。實票、登入畫面與入帳內容保存在授權的工作環境。

## 桌面驗收對照

| 問題 | 操作與證據 |
| --- | --- |
| 欄太小、易點到旁邊 | 按一次可點中整個輸入區，Tab 進入後有焦點邊界。測試預設及窄視窗，長欄值仍能完整編輯。 |
| 欄位框難拖 | 檢查原圖比例、放大後座標、拖曳起點、反向拉框與影像邊緣。若提供替代控制，獨立驗收。 |
| 辨識結果混在欄名 | 欄名在控制項外。候選只放值，狀態與需改的原因在值旁。用欄名和值同列的合成圖驗證。 |
| 批量確認範圍不明 | 顯示欄位、頁碼、選取數與狀態。驗證改值、篩選、勾選目前可確認列、跳到單票及返回。 |
| 完成與失敗只靠色彩 | 以文字說明處理中、候選、已確認、無值及錯誤。失敗後仍可定位或手動修正。 |

WCAG 2.2 的靶點尺寸與拖曳替代屬 Web 設計準則，在此用作桌面操作的查核參考。Windows 鍵盤、螢幕閱讀器、中文輸入法及 DPI 的實際結果以對應環境的測試記錄為準。 [W3C 靶點尺寸](https://www.w3.org/WAI/WCAG22/Understanding/target-size-minimum.html) · [W3C 拖曳替代](https://www.w3.org/WAI/WCAG22/Understanding/dragging-movements.html)

### 本次設計與程式的對照

- 桌面將文字輸入區設為至少 46 邏輯點高，主要動作至少 44 邏輯點，次要控制列的基準為 36 邏輯點。視窗窄於 1060 邏輯點時，左側縮圖欄改為頁面選擇器，預覽與覆核仍可並排。覆核欄依視窗限制可調整寬度。 [原生版面與欄位控制](../src/desktop.rs)
- 批量覆核提供目前頁或保留頁、欄位及待確認篩選。可在同一視窗修改值或選確認空白、不適用、有遮擋及待確認，再勾選並確認。 [批量覆核](../src/desktop/review.rs)
- 以 WCAG 相對亮度公式計算程式內各色，深青動作色、灰藍次要文字及琥珀色待確認文字在主要淺色面板上的比值分別約 6.75、7.37、7.70。這是色票計算，畫面中的焦點遮擋、透明度與高對比系統設定仍需另外檢查。 [W3C 文字對比](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html) · [色票及樣式](../src/desktop.rs)
