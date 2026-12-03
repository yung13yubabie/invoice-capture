# 文中 WSTP 匯入排查

文中數位進銷（DVIN）的流程圖把「電子發票證明聯 PDF 匯入」列在財政部電子發票整合服務平台的下載流程下。這個入口會辨別票種及內容，檔案出現在選檔清單只代表程式讀得到檔名。InvoiceCapture 的發票截圖 PDF 是可搜尋的影像留存文件。文中公開資料未提供以自訂 XMP 憑證欄位接入該入口的規格。[DVIN 流程圖](https://www.winton.com.tw/uploads/product/wstp/DV/dv-1-4.jpg) · [數位進銷主要功能](https://www.winton.com.tw/wstp-dv/wstp-dv-4/wstp-dv-7)

排查時，先在測試用戶或測試帳冊，以原版 WSTP、同一用戶、同一送件期別及同一進銷類別，從新資料夾匯入一份從財政部平台原樣下載、同公司同一期的已知有效證明聯。若有效證明聯可匯入，問題就縮小到截圖檔使用的匯入入口或格式。若有效證明聯也無資料，核對所選用戶、送件年月、憑證種類及模組版本。請在確認筆數與金額後再儲存帳務資料。[財政部 B2B 平台下載手冊第 13 頁](https://www.einvoice.nat.gov.tw/static/ptl/ein_upload/download/5581.pdf#page=13)

手開二聯式、三聯式發票可走文中的 DV 數位憑證與 DI 地端辨識流程，辨識後帶入營業稅資料並關聯票面。若要沿用 InvoiceCapture 已人工核對的值，文中另外提供的「EXCEL 轉入程式」涵蓋營業稅進銷資料。[文中手開票流程](https://www.winton.com.tw/uploads/product/wstp/DV/dv20260520.jpg) · [DV 與 DI 功能](https://www.winton.com.tw/wstp-dv/wstp-dv-2/wstp-dv-3) · [文中 Excel 轉入文宣](https://www.winton.com.tw/uploads/edm/20260115_wstp-www.jpg)

InvoiceCapture 的「匯出 Excel」會為每張保留且已核對票號的發票輸出一列，以文字保留統編前導零及手填的票面原文。可依文中該版的空白範本對照欄位。WSTP 的欄序、必填欄、日期及格式／稅別代號仍須用該版的原廠範本，以及測試帳冊的匯入結果確認。Excel 欄位對照表和截圖 PDF 可各自留存。

原廠公告引導現有 WSTP 客戶透過網路改版小幫手取得正式版及修正程式。公開下載區是免費工具，本次工作環境未取得可用的 WSTP 測試安裝及帳冊。[文中即時通](https://www.winton.com.tw/winton/tp/wnews.htm) · [免費工具下載](https://www.winton.com.tw/downloads)
