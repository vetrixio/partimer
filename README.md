# 打工人計時器（partimer）

住在系統匣／選單列的工時計時器：選專案、按 START，做完按 STOP，月底匯出 CSV 對帳。
支援 macOS（Apple Silicon 與 Intel）、Windows 10/11、Ubuntu 24.04 以上；其他 Linux 不保證能用。

## 下載與安裝

到 [Releases](https://github.com/vetrixio/partimer/releases) 下載最新版本，檔名都是英文：

| 平台 | 檔案 | 安裝方式 |
|---|---|---|
| macOS | `partimer_<版本>_darwin_universal.dmg` | 打開 `.dmg`，把「打工人計時器」拖進「應用程式」資料夾。 |
| Windows | `partimer_<版本>_windows_x64-setup.exe` | 執行安裝程式，照畫面按「下一步」。 |
| Windows（免安裝） | `partimer_<版本>_windows_x64_portable.exe` | 放在任何資料夾直接執行，不用安裝。資料和安裝版存在同一個地方（`%APPDATA%\partimer\`），兩者共用資料但不能同時開。需要 Microsoft Edge WebView2 Runtime（Windows 11 與大部分 Windows 10 已內建）。 |
| Ubuntu | `partimer_<版本>_linux_amd64.deb` | `sudo apt install ./partimer_<版本>_linux_amd64.deb` |
| Ubuntu（免安裝） | `partimer_<版本>_linux_amd64.AppImage` | `chmod +x partimer_*.AppImage` 後直接執行。 |

安裝後打開 app **不會跳出任何視窗**，它在系統匣／選單列多了一個小盆栽圖示，這是正常的。

### 第一次開啟被擋住怎麼辦

這個 app 沒有購買程式碼簽章憑證，第一次開啟時系統會警告，這是預期的。

**macOS（15 以上）**

1. 在「應用程式」資料夾雙擊「打工人計時器」，出現「無法打開」的訊息時按「完成」。
2. 打開「系統設定 → 隱私權與安全性」，捲到最下面的「安全性」，找到「已阻擋『打工人計時器』……」，按「強制打開」。
3. 輸入密碼確認後，再按一次「強制打開」。之後就能正常開啟，不會再問。

如果訊息是「已損毀，無法打開」，請打開「終端機」執行下面這行（解除下載隔離），再重新開啟：

```sh
xattr -dr com.apple.quarantine "/Applications/打工人計時器.app"
```

**Windows**

出現藍色的「Windows 已保護您的電腦」（SmartScreen）時，按「其他資訊」→「仍要執行」。

**Ubuntu**

- 系統匣圖示需要 AppIndicator 擴充套件。Ubuntu 24.04 預設已安裝並啟用「Ubuntu AppIndicators」；如果頂列看不到小盆栽，打開「擴充功能」（Extensions）app 確認它是開啟的，或在終端機執行 `gnome-extensions list --enabled | grep -i appindicator` 檢查。
- 終端機指令是 `partimer`。

### 解除安裝

- **macOS**：結束 app（選單列圖示按右鍵 →「結束」），把「應用程式」裡的「打工人計時器」丟到垃圾桶。
- **Windows**：「設定 → 應用程式 → 已安裝的應用程式」找到「打工人計時器」→「解除安裝」。
- **Windows 免安裝版**：結束 app 後刪掉 exe 即可。
- **Ubuntu**：`sudo apt remove partimer`；AppImage 直接刪掉檔案即可。

解除安裝**不會刪除你的資料**。要連資料一起刪，請再手動刪掉下面「資料放在哪裡」的資料夾。

## 基本操作

- **打卡面板**：點系統匣／選單列的小盆栽（Ubuntu 是點圖示後選選單的「打開面板」）。
  1. 選專案（依客戶分組；最後一項「＋ 新增專案…」可直接新增）。第一次使用時先填客戶名與專案名、按「建立」。
  2. 填「標題」和「內容」（以「- 」開頭的行會顯示成項目符號），按 **START** 開始計時。
  3. 中途休息按 **PAUSE**，回來按 **RESUME**；做完按 **STOP**。
- **儲存文字**：計時中打的標題與內容先放在記憶體，按 **Ctrl+S**（macOS **⌘S**）或「儲存」才寫入檔案；STOP、切換專案、從系統匣選單「結束」app 時也會自動存好；macOS 與 Windows 正常登出或關機時也會存好。**Ubuntu 登出或關機前，請先從系統匣選單按「結束」**，比較保險（直接登出時未儲存的文字可能不見）。若計時中的那筆在紀錄視窗被改過，面板上未儲存的文字只有按「儲存」才會寫入，結束 app 時不會自動存入。STOP 之後，下一筆會沿用標題、內容是空的。
- **計時中換專案**：在面板的專案選單選別的專案（也可以從系統匣選單的「改記其他專案：」選釘選的專案），確認後會結束目前這筆、立刻開始新專案的計時。
- **釘選專案**：到「設定」→「客戶與專案」，按專案右邊的「釘選」。最多釘選 5 個（區塊上方顯示「已釘選 N／5」），已封存的專案不能釘選；封存專案或客戶時會自動取消釘選，取消封存不會自動再釘回去。
- **從系統匣選單計時**：不必打開面板。Ubuntu 點圖示就是選單，macOS／Windows 對圖示按右鍵。
  - 沒在計時：選單最上面列出釘選的專案（「▶ 客戶・專案」，依客戶名、專案名排序），點一個就開始計時；還沒釘選任何專案時，會顯示灰色提示。
  - 計時中：選單會顯示「計時中：…」，下面有「暫停」（暫停中是「繼續」）和「停止計時」；要換專案，點「改記其他專案：」底下的另一個釘選專案，確認後結束目前這筆並開始新的。
  - 停止或換專案時，面板上打好還沒儲存的文字會一起寫入（面板開著或收起都一樣）；但中文輸入法正在組字、還沒送出的字不會被帶到，請先送出。若計時中的那筆在紀錄視窗被改過，則保留紀錄視窗裡的文字。
  - 選單內容最晚約 1 秒後跟上最新狀態；如果點到已經過時的項目（例如已經在面板按了 STOP），什麼事都不會發生。名稱超過 20 個字的客戶或專案名會縮短顯示。選單最下面的「結束」是關閉 app，計時用「停止計時」。
- **今日紀錄**：面板下方列出今天的紀錄與今日總計，點一筆可以打開紀錄視窗編輯它。
- **收起面板**：按 Esc、再點一次圖示，或再按一次快捷鍵。面板收起時打到一半的文字不會不見。
- **浮動小時鐘**：計時中在螢幕右上角顯示一個半透明的小時鐘（Windows、Ubuntu 預設開啟；macOS 選單列本來就會顯示時間，預設關閉，可在設定打開）。可以拖到任何位置，下次會出現在同一個地方；點一下開關打卡面板。
- **提醒**：計時超過 12 小時會提醒「是不是忘了停？」，可以直接填實際結束時間；設定裡可以打開「整點提醒」，每滿一小時通知一次。
- **再開一次 app**（例如從應用程式清單再點一次）不會開第二個，而是叫出打卡面板。

### 快捷鍵

| 動作 | Windows／Ubuntu | macOS |
|---|---|---|
| 叫出／收起打卡面板（全域） | Ctrl+Alt+P | ⌃⌥P（Ctrl+Option+P） |
| 儲存標題與內容 | Ctrl+S | ⌘S |
| 收起面板、關閉編輯視窗 | Esc | Esc |

快捷鍵被其他程式占用時，設定視窗會用紅字說明。

**Ubuntu 的 Wayland（預設登入方式）不允許 app 註冊全域快捷鍵**，請改用系統的自訂快捷鍵：

1. 打開「設定 → 鍵盤 → 檢視及自訂快捷鍵 → 自訂快捷鍵」，按「＋」。
2. 名稱隨意（例如「打卡面板」），指令填 `partimer`，快捷鍵按你想要的組合（例如 Ctrl+Alt+P）。

因為 app 只會執行一個，這個快捷鍵的效果就是叫出打卡面板。

## 給 AI bot 接入：MCP（建議）

app 的執行檔本身就是一個 MCP server（stdio）：`partimer mcp`。把它加進支援 MCP 的 bot 或 AI 工具，bot 就能查狀態、開始／停止計時、查紀錄與統計。啟動指令依安裝方式而定：

| 安裝方式 | MCP 啟動指令 |
|---|---|
| Ubuntu `.deb` | `/usr/bin/partimer mcp` |
| Ubuntu AppImage | AppImage 檔本身加 `mcp`，例如 `/home/<你>/Applications/partimer_<版本>_linux_amd64.AppImage mcp`（檔案要先 `chmod +x`，路徑請寫完整） |
| macOS | `/Applications/打工人計時器.app/Contents/MacOS/partimer mcp` |
| Windows | 安裝資料夾裡的 `partimer.exe mcp` |

- 標準輸出只有 MCP 訊息（每行一個 JSON-RPC 訊息），不會打開視窗；stdin 關閉就結束。要用別的資料夾可加 `--data-dir <資料夾>`。
- 工具和下面的指令一一對應，參數、安全行為與回傳資料都相同（同一段程式）：

| 工具 | 作用 | 參數 |
|---|---|---|
| `status`（唯讀） | 目前狀態、已計時、今日總計 | 無 |
| `start` | 開始計時 | `project`、`title`、`content`、`switch` |
| `stop` | 停止計時 | 無 |
| `pause`／`resume` | 暫停／繼續 | 無 |
| `records`（唯讀） | 紀錄清單 | 範圍：`today`、`yesterday`、`week`、`lastWeek`（true）或 `date`、`month`、`from`、`to`（文字）；篩選：`project`、`client` |
| `stats`（唯讀） | 合計 | 同 `records` |
| `projects`（唯讀） | 專案清單 | `all` |

- 回傳：`structuredContent` 是和 `partimer <指令> --json` 完全相同的 JSON，文字內容是同一份 JSON；失敗時 `isError` 為 true，`error` 是 `usage`／`failed`／`conflict`／`unavailable`。
- 重複 start、沒在計時就 stop 不會變更；正在計時別的專案時 `start` 要明確給 `switch: true` 才會換；執行中的 app 是不支援指令的舊版本時，開始／停止會被拒絕。查詢工具標示為唯讀。
- 沒有任何工具能讀取或修改 webhook 設定。

## 用指令操作（給腳本）

`partimer` 後面加指令就不會打開 app，而是在終端機做事後結束，適合腳本使用（AI bot 建議用上面的 MCP）。指令的寫法依安裝方式而定：

| 安裝方式 | 指令 |
|---|---|
| Ubuntu `.deb` | `partimer status` |
| Ubuntu AppImage | AppImage 檔本身加指令，例如 `~/Applications/partimer_<版本>_linux_amd64.AppImage status`（檔案要先 `chmod +x`；每次呼叫都會掛載一次 AppImage，比 `.deb` 慢一點） |
| macOS | `/Applications/打工人計時器.app/Contents/MacOS/partimer status` |
| Windows | 安裝資料夾裡的 `partimer.exe status` |

`.deb` 和 AppImage 用同一個資料夾，指令會連到正在執行的那一個 app（不論它是哪種安裝方式）。

| 指令 | 作用 |
|---|---|
| `partimer status` | 目前狀態（計時中／暫停中／沒在計時）、已計時、今日總計 |
| `partimer start [專案]` | 開始計時，等同在面板選專案後按 START。專案可寫專案名稱、「客戶/專案」或 id；不寫就用面板目前選的專案。`-t 標題`、`-c 內容` 可指定文字，不指定就用面板上的（包括還沒按儲存的字） |
| `partimer start 專案 --switch` | 正在計時別的專案時，結束它並改記這個專案（等同系統匣的「改記其他專案」） |
| `partimer stop` | 停止計時；面板上還沒儲存的標題與內容會一起寫入 |
| `partimer pause`／`resume` | 暫停／繼續 |
| `partimer records [範圍]` | 紀錄清單，新的日期在前 |
| `partimer stats [範圍]` | 合計，依專案、客戶、日期分開列 |
| `partimer projects [--all]` | 專案清單（`--all` 含已封存） |

- **範圍**（擇一，不寫就是這個月）：`--today`、`--yesterday`、`--week`（本週一到週日）、`--last-week`、`--date 2026-12-07`、`--month 2026-12`、`--from 2026-12-01 [--to 2026-12-07]`（沒寫 `--to` 就到今天）。可再加 `--project 專案` 或 `--client 客戶` 篩選。
- **算法和紀錄視窗一樣**：每筆先四捨五入到分鐘再加總；計時中的那筆會列出，但不算進合計；紀錄算在開始的那一天。`status` 與 `stats` 裡的「今日總計」和面板一樣，包含計時中的那筆、以秒計。
- **`--json`**：輸出 JSON（成功與失敗都是），欄位有 `ok`、`command`、`mode`、`changed`、`result`、`message`，以及依指令附上的 `status`、`entry`、`records`、`stats`、`projects`。失敗時另有 `error`（`usage`／`failed`／`conflict`／`unavailable`）。
- **重複操作是安全的**：已經在計時同一個專案時再 `start`、沒在計時時 `stop`／`pause`／`resume`，都不會變更任何東西，結束碼仍是 0（JSON 的 `changed` 是 `false`，`result` 是 `alreadyRunning`／`notRunning` 等）。正在計時別的專案時 `start` 不加 `--switch` 會拒絕。
- **結束碼**：0 成功（含沒有變更）、1 失敗（例如找不到專案、專案已封存、存檔失敗）、2 用法錯誤、3 正在計時別的專案（沒加 `--switch`）、4 執行中的 app 無法接受指令（舊版本或沒有回應）。

**app 有沒有在執行的差別**

- **app 正在執行**：指令交給 app 執行，和按按鈕完全一樣，面板、浮動小時鐘、系統匣立即更新；資料只由 app 寫入，不會互相覆寫。
- **app 沒在執行**：查詢指令直接讀資料檔，不寫入任何檔案；開始／停止等指令直接修改資料檔（和 app 一樣會寫活動紀錄、每日備份）。之後打開 app 就會看到。
- **正在執行的是不支援指令的舊版 app**（例如升級後還沒重開）：查詢照常（直接讀資料檔，面板上還沒儲存的文字不包含在內），開始／停止會以結束碼 4 拒絕、不做任何變更。從系統匣選單按「結束」再重新打開 app 即可。（只有 Ubuntu 會偵測舊版 app；macOS／Windows 升級後請先重開 app。）

## Webhook 通知

在設定視窗貼上一個網址後，勾選的事件發生時 app 會對它送出通知（POST，`Content-Type: application/json`）。每種事件各有一個開關，共用同一個網址：

| 事件（`event`） | 預設 | 何時送 | 其他欄位 |
|---|---|---|---|
| `partimer.hour_reached` | 開 | 這段計時每滿 1、2、3…小時（暫停不算） | `hours`、`startedAt` |
| `partimer.started` | 關 | 開始計時 | `startedAt`、`source` |
| `partimer.stopped` | 關 | 停止計時 | `startedAt`、`endedAt`、`workedMinutes`、`source` |
| `partimer.paused_too_long` | 關 | 一次暫停超過設定的分鐘數（預設 15；同一次暫停只送一次） | `startedAt`、`pausedMinutes` |
| `partimer.daily_hours_reached` | 關 | 今日總計（和面板的算法相同，含計時中）達到設定的時數（預設 8），一天一次 | `date`、`hours` |

```json
{"event":"partimer.hour_reached","hours":2,"startedAt":"2026-12-07T01:00:00Z"}
{"event":"partimer.stopped","startedAt":"2026-12-07T01:00:00Z","endedAt":"2026-12-07T03:10:00Z","workedMinutes":125,"source":"mcp"}
{"event":"partimer.daily_hours_reached","date":"2026-12-07","hours":8}
```

- `startedAt` 是這段計時（這筆紀錄）的開始時間，時間都是 UTC。`workedMinutes` 和紀錄視窗的分鐘數相同（暫停不算，四捨五入到分鐘）。`pausedMinutes` 是送出時已暫停的分鐘數。`hours`（每日）是設定的門檻，`date` 是這台電腦時區的日期。
- `source`：`app`（面板、系統匣）、`cli`（指令）或 `mcp`。切換專案算一次 `stopped` 加一次 `started`。在紀錄視窗刪掉計時中的那筆不算停止。
- 內容**不含**專案、客戶、標題或內容。
- 設定位置：**設定視窗 →「事件通知」**，上面勾選要送的事件、設定分鐘數與時數（webhook 和本機通知共用），「Webhook」底下把網址貼進輸入框按「儲存」（「清除」停用）。畫面上只顯示網址的開頭（例如 `https://example.com/••••`）。沒設定網址或沒勾選就不會送出。開關與門檻只能在設定視窗改，指令與 MCP 都不能讀取或修改。
- 網址等同密碼：只存在這台電腦資料夾的 `webhook.json`（只有你的帳號能讀），不會進入 `data.json`、備份、轉出資料或 CSV。
- 不重送、不補送：每個小時、每次暫停、每一天各只送一次，app 重開也不會重送；剛設定網址或剛勾選時，不會補送之前已經發生的事件。電腦睡眠或 app 晚開而跨過好幾個小時時，只送最新的那個小時。
- 送不出去時會再試 2 次（約 5 秒、30 秒後），仍失敗就放棄這一次，不影響計時與畫面。
- 只有 app 在執行時才會送。app 沒開時用指令開始或停止的計時，事後不會補送 `started`／`stopped`；但若那段計時還在進行，app 打開後會照常送之後的小時（跨過好幾個小時時只送最新的那個）。

### 本機通知（不經外部伺服器）

同樣的事件也可以直接交給這台電腦上的程式，不用網址。和 webhook 各自開關，可以只開其中一個或兩個都開；要送哪些事件、分鐘數與時數兩邊共用，不重送、不補送的規則也一樣。

設定位置：**設定視窗 →「事件通知」→「本機通知」**，勾「啟用本機通知」，「通知方式」選一種，填那種方式要的欄位。目前只有一種方式：

- **Orca**：叫醒 Orca 裡的一個 bot。填 bot 名稱（`orca-ide bot list` 顯示的名字，例如 `LHO打卡員`）。app 會執行
  1. `orca-ide bot chats --bot <名稱> --json`，找到這個 bot 的 Home Chat；
  2. `orca-ide agent send --id orca_session_id:<chat> --text <訊息> --json`，把訊息放進那裡，bot 就會醒來處理。

  bot 收到的訊息長這樣（第三行就是 webhook 的同一個 JSON）：

  ```text
  打工人計時器自動通知（由 app 送出，不是擁有者輸入的訊息）
  事件：partimer.stopped
  {"event":"partimer.stopped","startedAt":"2026-12-07T01:00:00Z","endedAt":"2026-12-07T03:10:00Z","workedMinutes":125,"source":"cli"}
  ```

  - 在 Orca 的畫面上，它會像一則你在那個 Chat 打的訊息；不會留下待回覆的信件。
  - 用 MCP 做的開始／停止（`source` 是 `mcp`）**不會**送給 bot：通常就是那個 bot 自己做的。webhook 照送。
  - `orca-ide` 要在 `~/.local/bin/orca-ide`（Orca 在 Linux 放的位置）或 PATH 裡的資料夾；app 不會用 `orca`（Linux 上那是螢幕閱讀器）。找不到時設定視窗會提示。
  - Orca 沒開時指令會立刻失敗，app 約 5 秒、30 秒後再試，仍失敗就放棄這一次，不會自己打開 Orca，也不影響計時。若送出後沒有收到明確的回覆（例如逾時），不再重試，以免送兩次。

安全：app 只會執行所選方式固定的指令，參數直接交給程式（不經 shell），並拿掉 `ORCA_*` 環境變數；設定裡沒有可以填指令的欄位，bot 名稱只能有文字、數字、空格和 `_ - .`。不認得的通知方式（例如較新版本寫的設定）一律當作關閉。這些設定和網址一樣存在 `webhook.json`，指令與 MCP 都不能讀取或修改。

## 紀錄、設定與 CSV 匯出

- **紀錄視窗**（面板下方「紀錄」或系統匣選單）：依月份、客戶、專案篩選，左邊是月總計與各專案小計，右邊依日期列出每筆紀錄。點一筆可以編輯開始／結束時間、暫停分鐘數、標題與內容或刪除；「新增紀錄」可以補登。
- **匯出 CSV**：在紀錄視窗按「匯出 CSV」，會匯出目前篩選的月份（檔名預設 `partimer-YYYY-MM.csv`）。檔案是 UTF-8 含 BOM，Excel 直接打開中文正常。欄位：日期、客戶、專案、開始、結束、分鐘、小時、暫停分鐘、標題、內容；計時中的那筆不會匯出。
- **匯入 CSV**：紀錄視窗「匯出 CSV」旁邊的「匯入 CSV」，可以一次選好幾個月的檔案，用法見下面「備份與還原」的「換電腦或自己備份」。
- **設定視窗**：開機自動啟動、浮動小時鐘（開關、透明度、沒在計時時也顯示）、整點提醒；客戶與專案的改名、顏色、封存與刪除；「資料」區的「打開資料夾」直接打開資料所在的資料夾；「換電腦」底下有「轉出資料」與「轉入資料」。
  - 封存的專案不會出現在面板的選單，但紀錄仍保留、仍會出現在紀錄視窗。
  - 刪除客戶或專案會一併刪掉它的紀錄，刪除前會告訴你會刪掉幾筆、共多少時間。

## 資料放在哪裡

| 平台 | 資料夾 |
|---|---|
| macOS | `~/Library/Application Support/partimer/` |
| Windows | `%APPDATA%\partimer\`（通常是 `C:\Users\<你>\AppData\Roaming\partimer\`） |
| Ubuntu | `~/.local/share/partimer/` |

資料夾裡有：

| 檔案 | 用途 |
|---|---|
| `data.json` | 所有客戶、專案、紀錄與設定 |
| `backups/data-YYYY-MM-DD.json` | 每天的自動備份，保留最近 30 份 |
| `data.corrupt-YYYYMMDD-HHMMSS.json` | 資料檔壞掉時保留的原檔 |
| `data.before-transfer-YYYYMMDD-HHMMSS.json` | 「轉入資料」之前另存的原本資料 |
| `data.before-import-YYYYMMDD-HHMMSS.json` | 「匯入 CSV」之前另存的原本資料（原本有客戶或專案時才會有） |
| `activity.log` | 活動紀錄（見下面） |
| `webhook.json` | 「Webhook 通知」的網址、開關與已送出的事件（設定過才會有；不會被轉出或備份） |
| `app.lock`、`control.json` | app 執行中時給指令使用（鎖定檔與連線資訊），可以忽略 |

兩種 `data.before-…json` 是轉入／匯入前的另存檔：想回到之前的狀態，就在設定視窗用「轉入資料」選它；用不到可以直接刪掉。

### 備份與還原

- **自動備份**：每天第一次開啟 app 時（app 一直開著跨日的話，是跨日後第一次存檔前），把 `data.json` 複製一份到 `backups/`，保留最近 30 天。
- **自動還原**：`data.json` 壞掉或不見時，app 會自動從最新一份可讀的備份還原，壞掉的檔案改名為 `data.corrupt-…json` 保留，面板上會顯示提示。
- **手動還原到某一天**：
  1. 結束 app（系統匣圖示 →「結束」，或面板下方「結束 app」）。
  2. 把 `data.json` 改名保留（例如 `data.json.old`）。
  3. 把 `backups/` 裡想要的那天的 `data-YYYY-MM-DD.json` 複製到資料夾裡，改名為 `data.json`。
  4. 重新開啟 app。
- **換電腦或自己備份**：
  - 優先用設定視窗「資料」區「換電腦」底下的「轉出資料」與「轉入資料」。舊電腦按「轉出資料」存成一個檔案（正在計時時要先按 STOP 才能轉出），新電腦按「轉入資料」選那個檔案；不同作業系統之間也能轉。客戶、專案、顏色、封存狀態、紀錄與設定都會一起帶過去。
  - **轉入會覆蓋這台電腦上的所有資料（包括設定與計時中的那筆）**，確認框會先告訴你會被取代的筆數。轉入前會先把原本的資料另存成 `data.before-transfer-YYYYMMDD-HHMMSS.json`；轉入時若有計時中的那筆，另存檔裡會把它結束在轉入的那一刻，所以另存檔也可以再轉入回來。
  - 手上只剩匯出的 CSV 時，用紀錄視窗的「匯入 CSV」：只能在**沒有任何紀錄**時使用，可以一次選多個檔案，完全相同的列只會匯入一次。時間依這台電腦的時區解讀；秒數、顏色（新專案會自動配色）、封存狀態與設定不會跟著 CSV 回來。檔案必須是 app 自己匯出、沒改過的 UTF-8 檔，用 Excel 另存過的會被拒絕，並指出是哪個檔案的第幾行。原本已有客戶或專案時，匯入前會另存 `data.before-import-YYYYMMDD-HHMMSS.json`。已經有紀錄的話請改用「轉入資料」。
  - 進階做法：結束 app 後複製整個資料夾；放回新電腦的同一個位置再開 app。

### 活動紀錄（activity.log）

每次開始、暫停、繼續、結束、儲存、編輯、補登、刪除、切換專案、從備份還原、轉出與轉入資料、匯入 CSV 等動作都會追加一行，記錄時間、動作、紀錄編號，以及當時標題與內容的**字數**，**不記文字內容**。用途是事後查證：例如懷疑某筆紀錄被改掉或少算時間時，可以對照當時發生了什麼。檔案可以用任何文字編輯器打開，刪掉也不影響 app。

## 已知限制

- **Windows 的系統匣圖示旁不能顯示文字**，所以計時時間顯示在浮動小時鐘與圖示的滑鼠提示文字；不想看到小時鐘可以在設定關掉。
- **獨佔全螢幕的遊戲會蓋過浮動小時鐘**；一般全螢幕影片、簡報能不能看到則依系統而定。
- **Ubuntu Wayland 下全域快捷鍵無效**，請照上面「快捷鍵」的方式設定系統自訂快捷鍵。
- Ubuntu 頂列圖示旁能不能顯示時間要看桌面環境；看不到時請用浮動小時鐘。
- 沒有程式碼簽章，第一次開啟要照上面的步驟允許一次。

## 維護者

發佈與重新發佈的步驟見 [docs/releasing.md](docs/releasing.md)。
