# 文中 WSTP 匯入排查

文中數位進銷（DVIN）的流程圖把「電子發票證明聯 PDF 匯入」列在財政部電子發票整合服務平台的下載流程下。這個入口會辨別票種及內容，檔案出現在選檔清單只代表程式讀得到檔名。InvoiceCapture 的發票截圖 PDF 是可搜尋的影像留存文件。文中公開資料未提供以自訂 XMP 憑證欄位接入該入口的規格。[DVIN 流程圖](https://www.winton.com.tw/uploads/product/wstp/DV/dv-1-4.jpg) · [數位進銷主要功能](https://www.winton.com.tw/wstp-dv/wstp-dv-4/wstp-dv-7)

排查時，先在測試用戶或測試帳冊，以原版 WSTP、同一用戶、同一送件期別及同一進銷類別，從新資料夾匯入一份從財政部平台原樣下載、同公司同一期的已知有效證明聯。若有效證明聯可匯入，問題就縮小到截圖檔使用的匯入入口或格式。若有效證明聯也無資料，核對所選用戶、送件年月、憑證種類及模組版本。請在確認筆數與金額後再儲存帳務資料。[財政部 B2B 平台下載手冊第 13 頁](https://www.einvoice.nat.gov.tw/static/ptl/ein_upload/download/5581.pdf#page=13)

手開二聯式、三聯式發票可走文中的 DV 數位憑證與 DI 地端辨識流程，辨識後帶入營業稅資料並關聯票面。若要沿用 InvoiceCapture 已人工核對的值，文中另外提供的「EXCEL 轉入程式」涵蓋營業稅進銷資料。[文中手開票流程](https://www.winton.com.tw/uploads/product/wstp/DV/dv20260520.jpg) · [DV 與 DI 功能](https://www.winton.com.tw/wstp-dv/wstp-dv-2/wstp-dv-3) · [文中 Excel 轉入文宣](https://www.winton.com.tw/uploads/edm/20260115_wstp-www.jpg)

InvoiceCapture 的「匯出 Excel → 一般欄位表」會為每張保留且已核對票號的發票輸出一列，以文字保留統編前導零及手填的票面原文。可依文中該版的空白範本對照欄位。WSTP 的欄序、必填欄、日期及格式／稅別代號仍須用該版的原廠範本，以及測試帳冊的匯入結果確認。Excel 欄位對照表和截圖 PDF 可各自留存。

原廠公告引導現有 WSTP 客戶透過網路改版小幫手取得正式版及修正程式。公開下載區是免費工具，本次工作環境未取得可用的 WSTP 測試安裝及帳冊。[文中即時通](https://www.winton.com.tw/winton/tp/wnews.htm) · [免費工具下載](https://www.winton.com.tw/downloads)

## 提供的 PDF 與 Excel 樣本

PDF 與 Excel 分屬不同公司，僅各自驗證結構。參考 PDF 使用 A5 版面、可見 Unicode 文字和向量表格。內有頁面呈現電子發票證明聯。InvoiceCapture 輸出以影片截圖、搜尋文字層及頁級 XMP 保存紙本憑證。財政部平台的 A4、A5 和 5.7 公分等下載選項可用於對照原始證明聯。PDF 檔案的簽章物件與電子發票介接傳輸適用的簽章要求是不同層次。[平台查詢與下載手冊](https://www.einvoice.nat.gov.tw/static/ptl/ein_upload/download/5580.pdf#page=13) · [財政部證明聯列印規格](https://law-out.mof.gov.tw/Download.ashx?FileID=53599&id=FL041411&type=LAW)

Excel 樣本為大平台銷項電子發票雙表。主檔 `btb411w_xls1` 的第一列有 27 個表頭，明細 `btb411w_xls2` 有 10 個表頭。有值的格子採文字型別，包括統編、數量及金額。InvoiceCapture 的「大平台欄位對照（雙表）」依此結構輸出已核對的資料。缺少開立時間的紙本保留日期，電子發票狀態、平台代號、載具、MIG 及傳輸資訊留空。品名可放入明細，紙本上無已核對的數量、單價、金額時留空。

樣本驗證了大平台匯出的工作表、欄序和文字型別。文中 EXCEL 轉檔系統 V24 的紙本必填規則和 WSTP V26.31.48 的實際匯入，仍須在該版測試帳冊驗證。已確認的進項手開三聯式與銷項一般稅額電子發票有不同的申報格式代號，應依票種及交易方向套用。[財政部營業稅作業要點](https://law-out.mof.gov.tw/LawContent.aspx?id=GL009478)
